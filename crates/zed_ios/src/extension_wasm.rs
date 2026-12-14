use anyhow::{Context as _, Result, bail, ensure};
use sha2::{Digest, Sha256};
use wasmi::{Caller, Config, Engine, Error, Linker, Module, Store, StoreLimitsBuilder, Val};
use wasmparser::{Parser, Payload};

const HTML_COMPONENT: &str = "cf6b564805e3897b26b7b26b0ba467eae05793e458cef849b9544010cc9d9fc7";
const TOML_COMPONENT: &str = "196fb18a46c5de6c8cad193b139b71da1e70398cd39e590be58a5f4dc3b296b3";

struct State {
    limits: wasmi::StoreLimits,
    route: Option<i32>,
    defaults: Vec<i32>,
}

fn read_string(memory: &[u8], address: usize) -> Result<&str> {
    let pair = memory.get(address..address + 8).context("WIT ABI")?;
    let pointer = u32::from_le_bytes(pair[..4].try_into()?) as usize;
    let size = u32::from_le_bytes(pair[4..].try_into()?) as usize;
    Ok(std::str::from_utf8(
        memory.get(pointer..pointer + size).context("WIT UTF-8")?,
    )?)
}

// Only these two verified WIT 0.7.0 guests use this canonical ABI.
// Never use the registry's server names to select an executable.
pub(super) fn start(component: &[u8]) -> Result<bool> {
    ensure!(
        format!("{:x}", Sha256::digest(component)) == HTML_COMPONENT,
        "Composant HTML non reconnu"
    );
    run(component, "vscode-html-language-server", "zed-ios:html")
}

pub(super) fn start_toml(component: &[u8]) -> Result<()> {
    ensure!(
        format!("{:x}", Sha256::digest(component)) == TOML_COMPONENT,
        "Composant TOML non reconnu"
    );
    run(component, "taplo", "zed-ios:taplo")?;
    Ok(())
}

fn run(component: &[u8], server: &'static str, bridge: &'static str) -> Result<bool> {
    let taplo = server == "taplo";
    let mut core = None;
    for payload in Parser::new(0).parse_all(component) {
        if let Payload::ModuleSection {
            unchecked_range, ..
        } = payload?
        {
            core = component.get(unchecked_range);
            break;
        }
    }
    let mut config = Config::default();
    config.consume_fuel(true);
    let engine = Engine::new(&config);
    let module = Module::new(&engine, core.context("Module WebAssembly absent")?)?;
    let limits = StoreLimitsBuilder::new()
        .memory_size(16 * 1024 * 1024)
        .instances(1)
        .build();
    let mut store = Store::new(
        &engine,
        State {
            limits,
            route: None,
            defaults: Vec::new(),
        },
    );
    store.limiter(|state| &mut state.limits);
    store.set_fuel(6_000_000)?;
    let mut linker = Linker::new(&engine);
    for import in module.imports() {
        let key = format!("{}:{}", import.module(), import.name());
        let function_type = import
            .ty()
            .func()
            .context("Import WebAssembly non pris en charge")?
            .clone();
        linker.func_new(
            import.module(),
            import.name(),
            function_type,
            move |mut caller: Caller<'_, State>, arguments, results| {
                let memory = caller
                    .get_export("memory")
                    .and_then(|export| export.into_memory())
                    .ok_or_else(|| Error::new("memory"))?;
                let argument = |index: usize| {
                    arguments
                        .get(index)
                        .and_then(Val::i32)
                        .map(|address| address as u32 as usize)
                        .ok_or_else(|| Error::new("ABI"))
                };
                match key.as_str() {
                    "wasi_snapshot_preview1:environ_sizes_get" => {
                        memory.write(&mut caller, argument(0)?, &1u32.to_le_bytes())?;
                        memory.write(&mut caller, argument(1)?, &6u32.to_le_bytes())?;
                        results[0] = Val::I32(0);
                    }
                    "wasi_snapshot_preview1:environ_get" => {
                        memory.write(
                            &mut caller,
                            argument(0)?,
                            &(argument(1)? as u32).to_le_bytes(),
                        )?;
                        memory.write(&mut caller, argument(1)?, b"PWD=/\0")?;
                        results[0] = Val::I32(0);
                    }
                    "zed:extension/platform:current-platform" if taplo => {
                        // WIT 0.7 has no iOS variant. Use the Darwin/ARM64
                        // enum tags for the in-process adapter only.
                        memory.write(&mut caller, argument(0)?, &[0, 0])?;
                    }
                    "$root:[resource-drop]worktree" => {}
                    "$root:[method]worktree.id" if taplo => results[0] = Val::I64(1),
                    "$root:get-settings" if taplo => {
                        let string = |i| -> std::result::Result<&[u8], Error> {
                            let p = argument(i)?;
                            memory
                                .data(&caller)
                                .get(p..p + argument(i + 1)?)
                                .ok_or_else(|| Error::new("settings"))
                        };
                        if string(4)? != b"lsp" || argument(6)? != 1 || string(7)? != b"taplo" {
                            return Err(Error::new("Unexpected settings key"));
                        }
                        let pointer = caller
                            .data_mut()
                            .defaults
                            .pop()
                            .ok_or_else(|| Error::new("Missing settings"))?;
                        let output = argument(9)?;
                        memory.write(&mut caller, output, &[0])?;
                        memory.write(&mut caller, output + 4, &pointer.to_le_bytes())?;
                        memory.write(&mut caller, output + 8, &2u32.to_le_bytes())?;
                    }
                    "$root:[method]worktree.which" => {
                        let begin = argument(1)?;
                        if memory.data(&caller).get(begin..begin + argument(2)?)
                            != Some(server.as_bytes())
                        {
                            return Err(Error::new("Unknown service"));
                        }
                        // The guest owns the canonical string returned by which().
                        let pointer = caller
                            .data_mut()
                            .route
                            .take()
                            .ok_or_else(|| Error::new("Unallocated route"))?;
                        let output = argument(3)?;
                        memory.write(&mut caller, output, &[1])?;
                        memory.write(&mut caller, output + 4, &pointer.to_le_bytes())?;
                        memory.write(
                            &mut caller,
                            output + 8,
                            &(bridge.len() as u32).to_le_bytes(),
                        )?;
                    }
                    _ => return Err(Error::new(format!("Import indisponible : {key}"))),
                }
                Ok(())
            },
        )?;
    }
    let instance = linker.instantiate(&mut store, &module)?.start(&mut store)?;
    let memory = instance
        .get_memory(&store, "memory")
        .context("WIT memory")?;
    let allocate = instance.get_typed_func::<(i32, i32, i32, i32), i32>(&store, "cabi_realloc")?;
    instance
        .get_typed_func::<(), ()>(&store, "init-extension")?
        .call(&mut store, ())?;
    let route = allocate.call(&mut store, (0, 0, 1, bridge.len() as i32))?;
    memory.write(&mut store, route as usize, bridge.as_bytes())?;
    store.data_mut().route = Some(route);
    // One owned JSON string per settings request (command and options).
    for _ in 0..if taplo { 2 } else { 0 } {
        let defaults = allocate.call(&mut store, (0, 0, 1, 2))?;
        memory.write(&mut store, defaults as usize, b"{}")?;
        store.data_mut().defaults.push(defaults);
    }
    let mut formatter = false;
    for method in [
        "language-server-command",
        "language-server-initialization-options",
    ] {
        let pointer = allocate.call(&mut store, (0, 0, 1, server.len() as i32))?;
        memory.write(&mut store, pointer as usize, server.as_bytes())?;
        let guest = instance.get_typed_func::<(i32, i32, i32), i32>(&store, method)?;
        let result = guest.call(&mut store, (pointer, server.len() as i32, 1))?;
        let data = memory.data(&store);
        let result_address = result as u32 as usize;
        if data.get(result_address) != Some(&0) {
            bail!("{server} a refusé {method}")
        }
        if method == "language-server-command" {
            ensure!(
                read_string(data, result_address + 4)? == bridge,
                "Serveur {server} inconnu"
            );
            if taplo {
                let list = data
                    .get(result_address + 12..result_address + 20)
                    .context("Taplo arguments")?;
                let pointer = u32::from_le_bytes(list[..4].try_into()?) as usize;
                ensure!(
                    u32::from_le_bytes(list[4..].try_into()?) == 2
                        && read_string(data, pointer)? == "lsp"
                        && read_string(data, pointer + 8)? == "stdio",
                    "Commande Taplo inattendue"
                );
            }
        } else if data.get(result_address + 4) == Some(&1) {
            let options: serde_json::Value =
                serde_json::from_str(read_string(data, result_address + 8)?)?;
            formatter = options["provideFormatter"] == true;
        }
        instance
            .get_typed_func::<i32, ()>(&store, &format!("cabi_post_{method}"))?
            .call(&mut store, result)?;
    }
    Ok(formatter)
}
