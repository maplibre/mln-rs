---
[package]
edition = "2024"

[dependencies]
rustc-demangle = "=0.1.28"
wasmparser = { version = "=0.264.0", default-features = false, features = ["std", "simd"] }
---
//! Emit indices into the defined function list. All possible indirect targets
//! are roots, even ones never called with this style or on this platform.
use std::collections::BTreeSet;
use std::error::Error;
use std::io::{BufWriter, Write};

use wasmparser::{ElementItems, ExternalKind, Operator, Parser, Payload, TableInit, TypeRef};

fn main() -> Result<(), Box<dyn Error>> {
    let file = std::env::args_os().nth(1).ok_or("expected a named Wasm module")?;
    let bytes = std::fs::read(file)?;
    let mut out = BufWriter::new(std::io::stdout().lock());
    if std::env::args_os().nth(2).is_some_and(|arg| arg == "--symbols") {
        for (id, line) in std::io::stdin().lines().enumerate() {
            writeln!(out, "symbol {id} {}", rustc_demangle::demangle(&line?))?;
        }
    }
    let mut imported = 0;
    let mut index = 0;
    for payload in Parser::new(0).parse_all(&bytes) {
        match payload? {
            Payload::ImportSection(imports) => {
                for import in imports.into_imports() {
                    match import?.ty {
                        TypeRef::Func(_) => imported += 1,
                        TypeRef::Table(_) | TypeRef::FuncExact(_) => {
                            return Err("unsupported open table or exact import".into());
                        }
                        _ => {}
                    }
                }
            }
            Payload::ExportSection(exports) => {
                for export in exports {
                    let export = export?;
                    if export.kind == ExternalKind::Func && export.index >= imported {
                        writeln!(out, "export {} {}", export.index - imported, export.name)?;
                    }
                }
            }
            Payload::StartSection { func, .. } if func >= imported => writeln!(out, "start {}", func - imported)?,
            Payload::TableSection(tables) => {
                for table in tables {
                    if !matches!(table?.init, TableInit::RefNull) {
                        return Err("unsupported table initializer".into());
                    }
                }
            }
            Payload::GlobalSection(globals) => {
                for global in globals {
                    for op in global?.init_expr.get_operators_reader() {
                        if matches!(op?, Operator::RefFunc { .. }) {
                            return Err("unsupported function global".into());
                        }
                    }
                }
            }
            Payload::ElementSection(elements) => {
                for element in elements {
                    let ElementItems::Functions(functions) = element?.items else {
                        return Err("unsupported element expressions".into());
                    };
                    for function in functions {
                        let f = function?;
                        if f >= imported {
                            writeln!(out, "table {}", f - imported)?;
                        }
                    }
                }
            }
            Payload::CodeSectionEntry(body) => {
                let mut edges = BTreeSet::new();
                for op in body.get_operators_reader()? {
                    match op? {
                        Operator::Call { function_index } | Operator::ReturnCall { function_index } => {
                            if function_index >= imported {
                                edges.insert(function_index - imported);
                            }
                        }
                        Operator::RefFunc { function_index } if function_index >= imported => {
                            writeln!(out, "ref {}", function_index - imported)?;
                        }
                        Operator::CallRef { .. } | Operator::ReturnCallRef { .. } => {
                            return Err("unsupported typed function reference".into());
                        }
                        _ => {}
                    }
                }
                write!(out, "body {index}")?;
                for callee in edges {
                    write!(out, " {callee}")?;
                }
                writeln!(out)?;
                index += 1;
            }
            _ => {}
        }
    }
    out.flush()?;
    Ok(())
}
