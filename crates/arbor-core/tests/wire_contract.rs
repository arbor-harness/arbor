//! Keeps the Rust wire types in `arbor-core` in step with their TypeScript mirrors in
//! `desktop/src/types.ts`.
//!
//! The desktop window and browser interface serialize `Command`s as JSON and deserialize
//! `Update`s and `Snapshot`s against `desktop/src/types.ts`, which is maintained by hand. A
//! variant or field added or renamed on one side without updating the other fails silently at
//! runtime unless a test catches it here.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("arbor-core lives under crates/arbor-core")
        .to_path_buf()
}

fn read(relative: &str) -> String {
    let path = repo_root().join(relative);
    std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("could not read {}: {error}", path.display()))
}

/// Convert a Rust `PascalCase` variant name to `snake_case`, matching serde's
/// `rename_all = "snake_case"`.
fn to_snake(name: &str) -> String {
    let mut out = String::with_capacity(name.len() + 4);
    for (at, ch) in name.chars().enumerate() {
        if ch.is_ascii_uppercase() {
            if at > 0 {
                out.push('_');
            }
            out.push(ch.to_ascii_lowercase());
        } else {
            out.push(ch);
        }
    }
    out
}

/// Return the body inside the outermost `{ ... }` following `needle`.
fn brace_block<'a>(source: &'a str, needle: &str) -> &'a str {
    let start = source
        .find(needle)
        .unwrap_or_else(|| panic!("could not find `{needle}`"));
    let open = source[start..]
        .find('{')
        .map(|offset| start + offset)
        .unwrap_or_else(|| panic!("no opening brace after `{needle}`"));
    let mut depth = 0usize;
    for (offset, ch) in source[open..].char_indices() {
        match ch {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return &source[open + 1..open + offset];
                }
            }
            _ => {}
        }
    }
    panic!("unclosed brace block for `{needle}`");
}

/// Strip a `// ...` line comment outside of string literals.
fn strip_line_comment(line: &str) -> &str {
    line.split("//").next().unwrap_or("")
}

/// Extract top-level variant names of a Rust `pub enum <name>` as `snake_case` tags.
fn rust_enum_variants(source: &str, name: &str) -> BTreeSet<String> {
    let body = brace_block(source, &format!("pub enum {name}"));
    let mut variants = BTreeSet::new();
    let mut depth = 0i32;
    for raw in body.lines() {
        let line = strip_line_comment(raw).trim();
        if depth == 0
            && !line.is_empty()
            && !line.starts_with('#')
            && let Some(ident) = line
                .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                .next()
                .filter(|ident| ident.starts_with(|c: char| c.is_ascii_uppercase()))
        {
            variants.insert(to_snake(ident));
        }
        depth += line.matches('{').count() as i32;
        depth -= line.matches('}').count() as i32;
    }
    variants
}

/// Extract `pub <field>:` names from a Rust `pub struct <name>`.
fn rust_struct_fields(source: &str, name: &str) -> BTreeSet<String> {
    let body = brace_block(source, &format!("pub struct {name}"));
    let mut fields = BTreeSet::new();
    for raw in body.lines() {
        let line = strip_line_comment(raw).trim();
        if let Some(rest) = line.strip_prefix("pub ")
            && let Some((field, _)) = rest.split_once(':')
        {
            let field = field.trim();
            if !field.is_empty() && field.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
                fields.insert(field.to_owned());
            }
        }
    }
    fields
}

/// Return the TypeScript declaration slice starting at `header` up to the next `export `.
fn ts_declaration<'a>(source: &'a str, header: &str) -> &'a str {
    let start = source
        .find(header)
        .unwrap_or_else(|| panic!("could not find `{header}` in desktop/src/types.ts"));
    let rest = &source[start + header.len()..];
    match rest.find("\nexport ") {
        Some(end) => &rest[..end],
        None => rest,
    }
}

/// Extract every `{ type: '<tag>' ... }` discriminator in a TypeScript union declaration.
fn ts_tagged_variants(source: &str, name: &str) -> BTreeSet<String> {
    let block = ts_declaration(source, &format!("export type {name} ="));
    let mut tags = BTreeSet::new();
    let mut rest = block;
    while let Some(at) = rest.find("type: '") {
        let after = &rest[at + "type: '".len()..];
        if let Some(end) = after.find('\'') {
            tags.insert(after[..end].to_owned());
            rest = &after[end + 1..];
        } else {
            break;
        }
    }
    tags
}

/// Extract single-quoted string literals from a TypeScript string union like
/// `export type Column = 'backlog' | 'in_progress' | 'review' | 'done';`.
fn ts_string_union(source: &str, name: &str) -> BTreeSet<String> {
    let decl = ts_declaration(source, &format!("export type {name} ="));
    let line = decl.split(';').next().unwrap_or(decl);
    let mut values = BTreeSet::new();
    let mut rest = line;
    while let Some(open) = rest.find('\'') {
        let after = &rest[open + 1..];
        if let Some(close) = after.find('\'') {
            values.insert(after[..close].to_owned());
            rest = &after[close + 1..];
        } else {
            break;
        }
    }
    values
}

/// Extract top-level property names from a TypeScript `export interface <name> { ... }`.
fn ts_interface_fields(source: &str, name: &str) -> BTreeSet<String> {
    let body = brace_block(source, &format!("export interface {name}"));
    let mut fields = BTreeSet::new();
    let mut depth = 0i32;
    let mut in_comment = false;
    for raw in body.lines() {
        let trimmed = raw.trim();
        if in_comment {
            if trimmed.contains("*/") {
                in_comment = false;
            }
            continue;
        }
        if trimmed.starts_with("/*") {
            if !trimmed.contains("*/") {
                in_comment = true;
            }
            continue;
        }
        let line = strip_line_comment(trimmed).trim();
        if depth == 0
            && let Some((left, _)) = line.split_once(':')
        {
            let name = left.trim().trim_end_matches('?').trim();
            if !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
                fields.insert(name.to_owned());
            }
        }
        depth += line.matches('{').count() as i32;
        depth -= line.matches('}').count() as i32;
    }
    fields
}

fn assert_sets_match(label: &str, rust: &BTreeSet<String>, ts: &BTreeSet<String>) {
    let rust_only: Vec<&String> = rust.difference(ts).collect();
    let ts_only: Vec<&String> = ts.difference(rust).collect();
    assert!(
        rust_only.is_empty() && ts_only.is_empty(),
        "{label} drifted between Rust and desktop/src/types.ts:\n  only in Rust: {rust_only:?}\n  only in TypeScript: {ts_only:?}"
    );
}

#[test]
fn hub_commands_match_typescript_types() {
    let hub = read("crates/arbor-core/src/hub.rs");
    let ts = read("desktop/src/types.ts");
    let mut rust = rust_enum_variants(&hub, "Command");
    // Headless benchmark command, driven only by `arbor-server run` and never sent by the UI.
    assert!(rust.remove("run_unattended"));
    let ts = ts_tagged_variants(&ts, "Command");
    assert!(!rust.is_empty());
    assert_sets_match("Command", &rust, &ts);
}

#[test]
fn hub_changes_match_typescript_update_union() {
    let hub = read("crates/arbor-core/src/hub.rs");
    let ts = read("desktop/src/types.ts");
    let rust = rust_enum_variants(&hub, "Change");
    let ts = ts_tagged_variants(&ts, "Update");
    assert!(!rust.is_empty());
    assert_sets_match("Change / Update", &rust, &ts);
}

#[test]
fn shared_enums_match_typescript_types() {
    let ts = read("desktop/src/types.ts");
    for (file, rust_name, ts_name) in [
        ("crates/arbor-core/src/board.rs", "Column", "Column"),
        (
            "crates/arbor-core/src/agent.rs",
            "PermissionMode",
            "PermissionMode",
        ),
        ("crates/arbor-core/src/event.rs", "NoticeLevel", "Level"),
        ("crates/arbor-core/src/tree.rs", "NodeState", "NodeState"),
    ] {
        let source = read(file);
        let rust = rust_enum_variants(&source, rust_name);
        let ts = ts_string_union(&ts, ts_name);
        assert!(!rust.is_empty(), "parsed no variants for {rust_name}");
        assert_sets_match(&format!("{rust_name} / {ts_name}"), &rust, &ts);
    }
}

#[test]
fn snapshot_and_view_fields_match_typescript_interfaces() {
    let hub = read("crates/arbor-core/src/hub.rs");
    let ts = read("desktop/src/types.ts");
    for name in ["Snapshot", "RunView", "NodeView"] {
        let rust = rust_struct_fields(&hub, name);
        let ts = ts_interface_fields(&ts, name);
        assert!(!rust.is_empty(), "parsed no fields for {name}");
        assert_sets_match(name, &rust, &ts);
    }
}
