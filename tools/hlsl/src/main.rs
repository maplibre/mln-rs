//! Spike: compiles each program's HLSL ahead of time, with DXC, to the
//! SPIR-V that the Vulkan backend specializes and the DXIL that the D3D12
//! backend reads its variant into from root constants, and writes them
//! beside the program's source with a stamp of what they were compiled from.
//!
//! `mln-hlsl` compiles (DXC from `$DXC`, or `dxc` on the path, and
//! SPIR-V's optimizer from `$SPIRV_OPT`, or `spirv-opt` on the path); `mln-hlsl
//! --check` checks, without DXC, that each stamp matches what the sources
//! compose to now, as the crate's test does; `mln-hlsl --variants` compiles
//! every variant as D3D12 compiles it on the device, with its constants as
//! literals.

#[cfg(not(any(all(target_vendor = "apple", not(target_os = "macos")), target_family = "wasm")))]
mod generate;

#[cfg(not(any(all(target_vendor = "apple", not(target_os = "macos")), target_family = "wasm")))]
fn main() -> std::process::ExitCode {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let result = match arguments.first().map(String::as_str) {
        Some("--check") => generate::check(),
        Some("--variants") => generate::compile_static_variants(&generate::dxc()).map(|count| {
            println!("{count} stages compiled");
        }),
        _ => generate::generate(),
    };
    match result {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("mln-hlsl: {error}");
            std::process::ExitCode::FAILURE
        }
    }
}

#[cfg(any(all(target_vendor = "apple", not(target_os = "macos")), target_family = "wasm"))]
fn main() {}
