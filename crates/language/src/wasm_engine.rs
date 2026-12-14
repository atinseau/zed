//! Configuration of the Wasmtime engines that run WebAssembly grammars and extensions.

use anyhow::Result;
use tree_sitter::wasmtime;

/// The code that Wasmtime generates from WebAssembly modules.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum WasmCodegen {
    /// Cranelift compiles WebAssembly to machine code, which runs from executable memory.
    Native,
    /// Cranelift compiles WebAssembly to Pulley bytecode, which Wasmtime interprets.
    ///
    /// The bytecode runs without executable memory, which iOS does not let apps create.
    /// Running it requires the `pulley` feature of Wasmtime.
    Pulley,
}

impl WasmCodegen {
    /// The code generation that Zed uses on the current platform.
    pub const fn current_platform() -> Self {
        if cfg!(target_os = "ios") {
            Self::Pulley
        } else {
            Self::Native
        }
    }
}

/// Returns the Wasmtime configuration shared by the engines of grammars and extensions.
pub fn wasmtime_config(codegen: WasmCodegen) -> Result<wasmtime::Config> {
    let mut config = wasmtime::Config::new();
    match codegen {
        WasmCodegen::Native => {}
        WasmCodegen::Pulley => {
            // Pulley is little-endian like every platform that Zed supports.
            config.target("pulley64")?;
            // Pulley checks the bounds of every memory access, so the 4 GiB of address
            // space that Wasmtime reserves for each linear memory on 64-bit hosts only
            // saves copies when the memory grows. iOS limits the address space of an
            // app, and Zed creates a linear memory for each parser and each extension,
            // so use the reservations that Wasmtime uses on 32-bit hosts.
            config.memory_reservation(10 << 20);
            config.memory_reservation_for_growth(1 << 20);
        }
    }
    Ok(config)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tree_sitter::{Parser, WasmStore};

    #[test]
    fn test_wasmtime_config_creates_parser_stores() {
        for codegen in [WasmCodegen::Native, WasmCodegen::Pulley] {
            let engine = wasmtime::Engine::new(&wasmtime_config(codegen).unwrap()).unwrap();
            assert_eq!(engine.is_pulley(), codegen == WasmCodegen::Pulley);
            let mut parser = Parser::new();
            parser
                .set_wasm_store(WasmStore::new(&engine).unwrap())
                .unwrap();
        }
    }
}
