use anyhow::{Context as _, Result, bail, ensure};
use sha2::{Digest, Sha256};
use wasmi::{Caller, Config, Engine, Error, Linker, Module, Store, StoreLimitsBuilder, Val};
use wasmparser::{Parser, Payload};

const COMPONENT: &str = "cf6b564805e3897b26b7b26b0ba467eae05793e458cef849b9544010cc9d9fc7";
const SERVER: &str = "vscode-html-language-server";
const BRIDGE: &str = "zed-ios:html";

fn read_string(memory: &[u8], address: usize) -> Result<&str> {
    let pair = memory.get(address..address + 8).context("HTML ABI")?;
    let pointer = u32::from_le_bytes(pair[..4].try_into()?) as usize;
    let size = u32::from_le_bytes(pair[4..].try_into()?) as usize;
    Ok(std::str::from_utf8(
        memory.get(pointer..pointer + size).context("HTML UTF-8")?,
    )?)
}

// Zed HTML 0.3.2 uses a WIT 0.7.0 component. We implement just its HTML
// core module's canonical ABI. Never apply this layout to another component.
pub(super) fn start(component: &[u8]) -> Result<bool> {
    ensure!(
        format!("{:x}", Sha256::digest(component)) == COMPONENT,
        "Composant HTML non reconnu"
    );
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
    let module = Module::new(&engine, core.context("Module HTML absent")?)?;
    let limits = StoreLimitsBuilder::new()
        .memory_size(16 * 1024 * 1024)
        .instances(1)
        .build();
    let mut store = Store::new(&engine, (limits, None::<i32>));
    store.limiter(|state| &mut state.0);
    store.set_fuel(6_000_000)?;
    let mut linker = Linker::new(&engine);
    for import in module.imports() {
        let key = format!("{}:{}", import.module(), import.name());
        let function_type = import
            .ty()
            .func()
            .context("Import HTML non pris en charge")?
            .clone();
        linker.func_new(
            import.module(),
            import.name(),
            function_type,
            move |mut caller: Caller<'_, (wasmi::StoreLimits, Option<i32>)>, arguments, results| {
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
                    "$root:[resource-drop]worktree" => {}
                    "$root:[method]worktree.which" => {
                        let begin = argument(1)?;
                        if memory.data(&caller).get(begin..begin + argument(2)?)
                            != Some(SERVER.as_bytes())
                        {
                            return Err(Error::new("Unknown service"));
                        }
                        // The guest owns the canonical string returned by which().
                        let pointer = caller
                            .data_mut()
                            .1
                            .take()
                            .ok_or_else(|| Error::new("Unallocated route"))?;
                        let output = argument(3)?;
                        memory.write(&mut caller, output, &[1])?;
                        memory.write(&mut caller, output + 4, &pointer.to_le_bytes())?;
                        memory.write(
                            &mut caller,
                            output + 8,
                            &(BRIDGE.len() as u32).to_le_bytes(),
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
        .context("HTML memory")?;
    let allocate = instance.get_typed_func::<(i32, i32, i32, i32), i32>(&store, "cabi_realloc")?;
    instance
        .get_typed_func::<(), ()>(&store, "init-extension")?
        .call(&mut store, ())?;
    let route = allocate.call(&mut store, (0, 0, 1, BRIDGE.len() as i32))?;
    memory.write(&mut store, route as usize, BRIDGE.as_bytes())?;
    store.data_mut().1 = Some(route);
    let mut formatter = false;
    for method in [
        "language-server-command",
        "language-server-initialization-options",
    ] {
        let pointer = allocate.call(&mut store, (0, 0, 1, SERVER.len() as i32))?;
        memory.write(&mut store, pointer as usize, SERVER.as_bytes())?;
        let guest = instance.get_typed_func::<(i32, i32, i32), i32>(&store, method)?;
        let result = guest.call(&mut store, (pointer, SERVER.len() as i32, 1))?;
        let data = memory.data(&store);
        let result_address = result as u32 as usize;
        if data.get(result_address) != Some(&0) {
            bail!("HTML a refusé {method}")
        }
        if method == "language-server-command" {
            ensure!(
                read_string(data, result_address + 4)? == BRIDGE,
                "Serveur HTML inconnu"
            );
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
