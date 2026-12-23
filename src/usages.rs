//! Where a class, a function, a method… is imported and used, without a language server.
//!
//! Every file of the same language that holds the name is parsed (so comments and strings don't
//! count), and each place the name stands is asked what it means there: a local variable of that
//! name, something imported (followed to where it's from, as go to definition does), a member of
//! this or that. It's a usage when that leads to the definition asked about. A member of a value
//! whose type can't be read (`user.save()`) is kept apart, as possible. Runs off the UI thread,
//! only when asked, and nothing is kept.

use crate::buffer::Buffer;
use crate::definition::{self, Found, Target};
use crate::highlight::{self, Lang};
use regex::Regex;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use tree_sitter::Node;

const MAX_FILES: usize = 30_000;
const MAX_SIZE: u64 = 1_500_000;
/// More than anyone goes through: the search stops there and says so.
pub const MAX_USAGES: usize = 3000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Kind {
    Use,
    /// An import or re-export of it, or (C, C++) its declaration in a header.
    Import,
    /// The same name on a value whose type isn't known.
    Possible,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Usage {
    pub path: PathBuf,
    pub row: usize,
    /// The name's characters on its line.
    pub cols: std::ops::Range<usize>,
    /// The line, without its indent, and where the name is in it.
    pub line: String,
    pub at: std::ops::Range<usize>,
    pub kind: Kind,
}

#[derive(Clone, Debug, Default)]
pub struct Usages {
    pub name: String,
    /// What it is ("function", "class", "method of Shelf"…), and where, when that's known.
    pub what: String,
    pub definition: Option<Target>,
    pub list: Vec<Usage>,
    /// There were more than are listed.
    pub capped: bool,
}

/// What to look for, and where.
pub struct Ask {
    pub text: String,
    /// The cursor, in characters.
    pub pos: usize,
    pub file: PathBuf,
    /// The project's folder, then the folders added to it.
    pub roots: Vec<PathBuf>,
    /// Files open with changes not saved: their text as it is in the editor.
    pub unsaved: HashMap<PathBuf, String>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Family {
    Js,
    Rust,
    Java,
    C,
}

fn family(path: &Path) -> Option<(Family, Lang)> {
    let lang = highlight::detect(path)?;
    Some((
        match lang {
            Lang::TypeScript | Lang::Tsx | Lang::JavaScript => Family::Js,
            Lang::Rust => Family::Rust,
            Lang::Java => Family::Java,
            Lang::C | Lang::Cpp => Family::C,
            _ => return None,
        },
        lang,
    ))
}

/// Whether usages can be looked for in files like this one.
pub fn knows(path: &Path) -> bool {
    family(path).is_some()
}

// ---------------------------------------------------------------- what a name is, where it stands

#[derive(Clone, Debug, PartialEq)]
enum Role {
    /// It declares something, seen in `scope` (bytes); `top`: in the whole file and beyond.
    Decl { scope: (usize, usize), top: bool, what: &'static str },
    /// It declares a member of `of` (a class, an impl's type, an object…).
    Member { of: Option<String>, what: &'static str },
    /// C, C++: a declaration without its body.
    Proto { of: Option<String> },
    /// In an import (or a `… from` re-export).
    Import,
    /// `of.name`, `of::name`, `of->name`: what's before it, when it's a plain name.
    Of { of: Option<String>, colons: bool },
    /// A key: `{ name: … }`, `<A name=…>`.
    Key { of: Option<String> },
    Plain,
    /// Not the name of anything (an alias's own name in an import list…).
    Nothing,
}

#[derive(Clone, Debug)]
struct Spot {
    byte: usize,
    end: usize,
    role: Role,
    /// The class, impl or struct around it.
    inside: Option<String>,
}

struct Parsed {
    text: String,
    tree: tree_sitter::Tree,
    fam: Family,
}

fn parse(path: &Path, text: String) -> Option<Parsed> {
    let (fam, lang) = family(path)?;
    let mut p = tree_sitter::Parser::new();
    p.set_language(&crate::symbols::grammar(lang)?).ok()?;
    let tree = p.parse(&text, None)?;
    Some(Parsed { text, tree, fam })
}

const NAMES: &[&str] = &[
    "identifier", "type_identifier", "property_identifier", "shorthand_property_identifier", "shorthand_property_identifier_pattern", "private_property_identifier", "field_identifier", "shorthand_field_identifier", "namespace_identifier",
];

impl Parsed {
    /// Every place `name` stands in the code, and what it is there.
    fn spots(&self, name: &str) -> Vec<Spot> {
        let mut out = Vec::new();
        let root = self.tree.root_node();
        for (byte, _) in self.text.match_indices(name) {
            let end = byte + name.len();
            let edge = |c: Option<char>| c.is_none_or(|c| !(c.is_alphanumeric() || c == '_' || c == '$'));
            if !edge(self.text[..byte].chars().next_back()) || !edge(self.text[end..].chars().next()) {
                continue;
            }
            let Some(n) = root.descendant_for_byte_range(byte, end) else { continue };
            if n.start_byte() != byte || n.end_byte() != end || !NAMES.contains(&n.kind()) {
                continue;
            }
            let role = match self.fam {
                Family::Js => self.js(n),
                Family::Rust => self.rust(n),
                Family::Java => self.java(n),
                Family::C => self.c(n),
            };
            out.push(Spot { byte, end, role, inside: self.container(n) });
        }
        out
    }

    fn str(&self, n: Node) -> &str {
        &self.text[n.byte_range()]
    }

    fn field_str(&self, n: Node, field: &str) -> Option<String> {
        n.child_by_field_name(field).map(|c| self.bare(c))
    }

    /// A type's own name: without its path, generics, `&`…
    fn bare(&self, n: Node) -> String {
        let s = self.str(n);
        let s = s.split(['<', '(']).next().unwrap_or(s).trim().trim_start_matches(['&', '*']).trim_start_matches("mut ").trim();
        s.rsplit("::").next().unwrap_or(s).rsplit('.').next().unwrap_or(s).trim().to_string()
    }

    /// The type whose body `n` is in.
    fn container(&self, n: Node) -> Option<String> {
        let mut at = n;
        while let Some(p) = at.parent() {
            let named = match (self.fam, p.kind()) {
                (Family::Rust, "impl_item") => self.field_str(p, "type"),
                (Family::Rust, "trait_item" | "struct_item" | "enum_item") => self.field_str(p, "name"),
                (Family::Js, "class_declaration" | "class" | "abstract_class_declaration" | "interface_declaration" | "enum_declaration") => self.field_str(p, "name"),
                (Family::Js, "type_alias_declaration") => self.field_str(p, "name"),
                // An object of functions: `const api = { save() {} }`.
                (Family::Js, "variable_declarator") if p.child_by_field_name("value").is_some_and(|v| v.kind() == "object" && v.start_byte() <= n.start_byte()) => self.field_str(p, "name"),
                (Family::Java, "class_declaration" | "interface_declaration" | "enum_declaration" | "record_declaration" | "annotation_type_declaration") => self.field_str(p, "name"),
                (Family::C, "struct_specifier" | "class_specifier" | "union_specifier") => self.field_str(p, "name"),
                // A method's body outside its class: `void Shelf::add() {`.
                (Family::C, "function_definition") => p.child_by_field_name("declarator").and_then(|d| self.c_owner(d)),
                _ => None,
            };
            // (The name of the class itself isn't inside it.)
            if named.is_some() && p.child_by_field_name("name").is_none_or(|x| x.id() != n.id()) {
                return named;
            }
            at = p;
        }
        None
    }

    /// `Shelf` of a declarator like `*Shelf::add(int n)`.
    fn c_owner(&self, d: Node) -> Option<String> {
        let mut d = d;
        for _ in 0..8 {
            if d.kind() == "qualified_identifier" {
                // `shop::Shelf::add`: the last one before the name.
                match d.child_by_field_name("name").filter(|n| n.kind() == "qualified_identifier") {
                    Some(inner) => d = inner,
                    None => return self.field_str(d, "scope").filter(|s| !s.is_empty()),
                }
                continue;
            }
            d = d.child_by_field_name("declarator").or_else(|| d.named_child(0))?;
        }
        None
    }

    /// The nearest block around `n` (its function's, when it's among the parameters).
    fn scope(&self, n: Node) -> ((usize, usize), bool) {
        let mut at = n;
        while let Some(p) = at.parent() {
            let k = p.kind();
            let is = match self.fam {
                Family::Js => matches!(k, "statement_block" | "for_statement" | "for_in_statement" | "switch_body" | "function_expression" | "arrow_function" | "method_definition" | "catch_clause"),
                Family::Rust => matches!(k, "block" | "closure_expression" | "match_arm" | "for_expression") || k == "declaration_list" && p.parent().is_some_and(|g| g.kind() == "mod_item"),
                Family::Java => matches!(k, "block" | "for_statement" | "enhanced_for_statement" | "lambda_expression" | "catch_clause" | "constructor_body" | "switch_block" | "try_with_resources_statement"),
                Family::C => matches!(k, "compound_statement" | "for_statement" | "for_range_loop" | "lambda_expression" | "catch_clause"),
            };
            if is {
                return ((p.start_byte(), p.end_byte()), false);
            }
            at = p;
        }
        ((0, self.text.len()), true)
    }

    fn decl(&self, n: Node, what: &'static str) -> Role {
        let (scope, top) = self.scope(n);
        Role::Decl { scope, top, what }
    }

    fn local(&self, around: Node, what: &'static str) -> Role {
        Role::Decl { scope: (around.start_byte(), around.end_byte()), top: false, what }
    }

    fn above<'a>(&self, n: Node<'a>, kinds: &[&str]) -> Option<Node<'a>> {
        let mut at = n.parent();
        while let Some(p) = at {
            if kinds.contains(&p.kind()) {
                return Some(p);
            }
            at = p.parent();
        }
        None
    }

    /// `x.name`, `x::name`, `x->name`, read from the text (macros' insides have no structure).
    fn after(&self, n: Node) -> Option<Role> {
        let before = self.text[..n.start_byte()].trim_end();
        let (head, colons) = if let Some(h) = before.strip_suffix("::") {
            (h, true)
        } else if let Some(h) = before.strip_suffix("->") {
            (h, false)
        } else {
            let h = before.strip_suffix('.')?;
            // `...rest` and `0..n` aren't members.
            if h.ends_with('.') {
                return None;
            }
            (h.strip_suffix(['?', '!']).unwrap_or(h), false)
        };
        let head = head.trim_end();
        // `Vec::<T>::new`: the type before its arguments.
        let head = if colons && head.ends_with('>') { head.rfind("::<").or_else(|| head.rfind('<')).map_or(head, |i| &head[..i]) } else { head };
        let start = head.char_indices().rev().take_while(|(_, c)| c.is_alphanumeric() || matches!(c, '_' | '$')).last().map_or(head.len(), |(i, _)| i);
        let of = &head[start..];
        // `this.repo` is known by its last name, like `repo`.
        Some(Role::Of { of: (!of.is_empty()).then(|| of.to_string()), colons })
    }

    fn js(&self, n: Node) -> Role {
        let Some(p) = n.parent() else { return Role::Plain };
        let is = |f: &str| p.child_by_field_name(f).is_some_and(|c| c.id() == n.id());
        if self.above(n, &["import_statement"]).is_some() {
            return if p.kind() == "import_specifier" && is("alias") { Role::Nothing } else { Role::Import };
        }
        match p.kind() {
            "export_specifier" => {
                let from = self.above(n, &["export_statement"]).is_some_and(|e| e.child_by_field_name("source").is_some());
                return if is("alias") { Role::Nothing } else if from { Role::Import } else { Role::Plain };
            }
            "function_declaration" | "generator_function_declaration" | "function_signature" if is("name") => return self.decl(p, "function"),
            "class_declaration" | "abstract_class_declaration" if is("name") => return self.decl(p, "class"),
            "interface_declaration" if is("name") => return self.decl(p, "interface"),
            "type_alias_declaration" if is("name") => return self.decl(p, "type"),
            "enum_declaration" if is("name") => return self.decl(p, "enum"),
            "internal_module" | "module" if is("name") => return self.decl(p, "namespace"),
            "class" | "function_expression" if is("name") => return self.local(p, "function"),
            "type_parameter" if is("name") => return p.parent().and_then(|l| l.parent()).map_or(Role::Nothing, |f| self.local(f, "type")),
            "method_definition" | "method_signature" | "abstract_method_signature" if is("name") => return Role::Member { of: self.container(n), what: "method" },
            "public_field_definition" | "field_definition" | "property_signature" if is("name") || is("property") => return Role::Member { of: self.container(n), what: "field" },
            "enum_assignment" if is("name") => return Role::Member { of: self.container(n), what: "member" },
            "enum_body" => return Role::Member { of: self.container(n), what: "member" },
            // In an object: a function there is a member of it, anything else a key.
            "pair" if is("key") => {
                let func = p.child_by_field_name("value").is_some_and(|v| matches!(v.kind(), "arrow_function" | "function_expression"));
                let of = p.parent().and_then(|o| o.parent()).filter(|d| d.kind() == "variable_declarator").and_then(|d| self.field_str(d, "name"));
                return if func && of.is_some() { Role::Member { of, what: "method" } } else { Role::Key { of: None } };
            }
            "pair_pattern" if is("key") => return Role::Key { of: None },
            "jsx_attribute" => return Role::Key { of: None },
            _ => {}
        }
        // A name being bound: through the patterns, to what binds it.
        let (mut at, mut up) = (n, p);
        loop {
            let is = |f: &str| up.child_by_field_name(f).is_some_and(|c| c.id() == at.id());
            let through = match up.kind() {
                "object_pattern" | "array_pattern" | "rest_pattern" => true,
                "pair_pattern" => is("value"),
                "assignment_pattern" | "object_assignment_pattern" => is("left"),
                _ => false,
            };
            if !through {
                match up.kind() {
                    "variable_declarator" if is("name") => {
                        let func = up.child_by_field_name("value").is_some_and(|v| matches!(v.kind(), "arrow_function" | "function_expression"));
                        // `const { a } = require('./b')` is an import.
                        if up.child_by_field_name("value").is_some_and(|v| self.str(v).starts_with("require(")) {
                            return Role::Import;
                        }
                        return self.decl(up, if func { "function" } else { "variable" });
                    }
                    k @ ("required_parameter" | "optional_parameter" | "formal_parameters") if k == "formal_parameters" || is("pattern") => {
                        if let Some(f) = self.above(up, &["function_declaration", "generator_function_declaration", "function_expression", "arrow_function", "method_definition"]) {
                            // `constructor(private readonly repo: Repo)` makes a field too.
                            let prop = (0..up.named_child_count()).filter_map(|i| up.named_child(i as _)).any(|c| c.kind() == "accessibility_modifier") || self.str(up).starts_with("readonly ");
                            return if prop { Role::Member { of: self.container(n), what: "field" } } else { self.local(f, "parameter") };
                        }
                        return Role::Nothing;
                    }
                    "arrow_function" if is("parameter") => return self.local(up, "parameter"),
                    "catch_clause" if is("parameter") => return self.local(up, "variable"),
                    "for_in_statement" if is("left") => return self.local(up, "variable"),
                    _ => break,
                }
            }
            let Some(next) = up.parent() else { break };
            (at, up) = (up, next);
        }
        self.after(n).unwrap_or(Role::Plain)
    }

    fn rust(&self, n: Node) -> Role {
        let Some(p) = n.parent() else { return Role::Plain };
        let is = |f: &str| p.child_by_field_name(f).is_some_and(|c| c.id() == n.id());
        if self.above(n, &["use_declaration"]).is_some() {
            return if p.kind() == "use_as_clause" && is("alias") { Role::Nothing } else { Role::Import };
        }
        let what = match p.kind() {
            "function_item" | "function_signature_item" => "function",
            "struct_item" | "union_item" => "struct",
            "enum_item" => "enum",
            "trait_item" => "trait",
            "type_item" | "associated_type" => "type",
            "const_item" | "static_item" => "constant",
            "mod_item" => "module",
            "macro_definition" => "macro",
            _ => "",
        };
        if !what.is_empty() && is("name") {
            let member = p.parent().is_some_and(|l| l.kind() == "declaration_list" && l.parent().is_some_and(|g| matches!(g.kind(), "impl_item" | "trait_item")));
            return if member { Role::Member { of: self.container(p), what: if what == "function" { "method" } else { what } } } else { self.decl(p, what) };
        }
        match p.kind() {
            "enum_variant" if is("name") => return Role::Member { of: self.container(n), what: "variant" },
            "field_declaration" if is("name") => return Role::Member { of: self.container(n), what: "field" },
            "field_initializer" if is("field") || is("name") => return Role::Key { of: self.above(n, &["struct_expression"]).and_then(|s| self.field_str(s, "name")).map(|t| self.itself(n, t)) },
            "field_pattern" if is("name") && p.child_by_field_name("pattern").is_some() => return Role::Key { of: self.above(n, &["struct_pattern"]).and_then(|s| self.field_str(s, "type")).map(|t| self.itself(n, t)) },
            "type_parameters" | "type_parameter" | "constrained_type_parameter" if p.child_by_field_name("bounds").is_none_or(|b| b.start_byte() > n.start_byte()) => {
                return self.above(n, &["function_item", "impl_item", "struct_item", "enum_item", "trait_item", "type_item", "function_signature_item"]).map_or(Role::Nothing, |f| self.local(f, "type"));
            }
            _ => {}
        }
        // Bound by a pattern: a lower-case name (`None`, a constant and a variant are used, not bound).
        if self.str(n).chars().next().is_some_and(|c| c.is_lowercase() || c == '_') {
            let (mut at, mut up) = (n, p);
            loop {
                let is = |f: &str| up.child_by_field_name(f).is_some_and(|c| c.id() == at.id());
                let through = match up.kind() {
                    "tuple_pattern" | "ref_pattern" | "mut_pattern" | "reference_pattern" | "slice_pattern" | "captured_pattern" | "or_pattern" | "struct_pattern" | "field_pattern" => !is("type"),
                    "match_pattern" => !is("condition"),
                    "tuple_struct_pattern" => !is("type"),
                    _ => false,
                };
                if !through {
                    let bound = match up.kind() {
                        "let_declaration" if is("pattern") => Some(self.decl(up, "variable")),
                        "parameter" if is("pattern") => Some(self.above(up, &["function_item", "closure_expression"]).map_or(Role::Nothing, |f| self.local(f, "parameter"))),
                        "closure_parameters" => up.parent().map(|f| self.local(f, "parameter")),
                        "for_expression" if is("pattern") => Some(self.local(up, "variable")),
                        "match_arm" if is("pattern") => Some(self.local(up, "variable")),
                        "let_condition" if is("pattern") => self.above(up, &["if_expression", "while_expression", "match_arm"]).map(|f| self.local(f, "variable")),
                        _ => None,
                    };
                    match bound {
                        Some(r) => return r,
                        None => break,
                    }
                }
                let Some(next) = up.parent() else { break };
                (at, up) = (up, next);
            }
        }
        self.after(n).unwrap_or(Role::Plain)
    }

    /// `Self` is the type around it.
    fn itself(&self, n: Node, t: String) -> String {
        if t == "Self" { self.container(n).unwrap_or(t) } else { t }
    }

    fn java(&self, n: Node) -> Role {
        let Some(p) = n.parent() else { return Role::Plain };
        let is = |f: &str| p.child_by_field_name(f).is_some_and(|c| c.id() == n.id());
        if self.above(n, &["import_declaration"]).is_some() {
            return Role::Import;
        }
        if self.above(n, &["package_declaration"]).is_some() {
            return Role::Nothing;
        }
        let whole = |what| Role::Decl { scope: (0, self.text.len()), top: true, what };
        match p.kind() {
            "class_declaration" | "record_declaration" if is("name") => return whole("class"),
            "interface_declaration" | "annotation_type_declaration" if is("name") => return whole("interface"),
            "enum_declaration" if is("name") => return whole("enum"),
            // A constructor is part of its class.
            "constructor_declaration" | "compact_constructor_declaration" if is("name") => return Role::Nothing,
            "method_declaration" if is("name") => return Role::Member { of: self.container(n), what: "method" },
            "enum_constant" if is("name") => return Role::Member { of: self.container(n), what: "constant" },
            "variable_declarator" if is("name") => {
                return match p.parent().map(|g| g.kind()) {
                    Some("field_declaration" | "constant_declaration") => Role::Member { of: self.container(n), what: "field" },
                    _ => self.decl(p, "variable"),
                };
            }
            "formal_parameter" | "spread_parameter" | "catch_formal_parameter" if is("name") => {
                return self.above(p, &["method_declaration", "constructor_declaration", "lambda_expression", "catch_clause", "record_declaration"]).map_or(Role::Nothing, |f| self.local(f, "parameter"));
            }
            "inferred_parameters" => return p.parent().map_or(Role::Nothing, |f| self.local(f, "parameter")),
            "lambda_expression" if is("parameters") => return self.local(p, "parameter"),
            "enhanced_for_statement" if is("name") => return self.local(p, "variable"),
            "resource" if is("name") => return self.decl(p, "variable"),
            "instanceof_expression" | "type_pattern" if is("name") => return self.decl(p, "variable"),
            "type_parameter" => return p.parent().and_then(|l| l.parent()).map_or(Role::Nothing, |f| self.local(f, "type")),
            _ => {}
        }
        self.after(n).unwrap_or(Role::Plain)
    }

    fn c(&self, n: Node) -> Role {
        let Some(p) = n.parent() else { return Role::Plain };
        let is = |f: &str| p.child_by_field_name(f).is_some_and(|c| c.id() == n.id());
        let whole = |what| Role::Decl { scope: (0, self.text.len()), top: true, what };
        match p.kind() {
            "struct_specifier" | "union_specifier" if is("name") && p.child_by_field_name("body").is_some() => return whole("struct"),
            "class_specifier" if is("name") && p.child_by_field_name("body").is_some() => return whole("class"),
            "enum_specifier" if is("name") && p.child_by_field_name("body").is_some() => return whole("enum"),
            "enumerator" if is("name") => return whole("constant"),
            "preproc_def" | "preproc_function_def" if is("name") => return whole("macro"),
            "namespace_definition" if is("name") => return whole("namespace"),
            "alias_declaration" if is("name") => return whole("type"),
            _ => {}
        }
        // Declarators: `*name(int a)[3] = …`, to the declaration they're in.
        let (mut at, mut up, mut func, mut of) = (n, p, false, None);
        loop {
            let is = |f: &str| up.child_by_field_name(f).is_some_and(|c| c.id() == at.id());
            match up.kind() {
                "qualified_identifier" if is("name") => of = of.or_else(|| self.field_str(up, "scope")),
                "pointer_declarator" | "reference_declarator" | "array_declarator" | "parenthesized_declarator" => {}
                "init_declarator" if is("declarator") => {}
                "function_declarator" if is("declarator") => func = true,
                "function_definition" if is("declarator") => {
                    let of = of.or_else(|| self.above(up, &["class_specifier", "struct_specifier"]).and_then(|c| self.field_str(c, "name")));
                    return if of.is_some() { Role::Member { of, what: "method" } } else { whole("function") };
                }
                "field_declaration" if is("declarator") => {
                    let of = self.container(n);
                    return if func { Role::Proto { of } } else { Role::Member { of, what: "field" } };
                }
                "declaration" if is("declarator") => {
                    let in_class = self.above(up, &["class_specifier", "struct_specifier", "compound_statement"]).filter(|c| c.kind() != "compound_statement");
                    if func {
                        return Role::Proto { of: of.or_else(|| in_class.and_then(|c| self.field_str(c, "name"))) };
                    }
                    return if self.str(up).starts_with("extern ") { Role::Proto { of } } else { self.decl(up, "variable") };
                }
                "parameter_declaration" | "optional_parameter_declaration" if is("declarator") => {
                    return self.above(up, &["function_definition", "lambda_expression"]).map_or(Role::Nothing, |f| self.local(f, "parameter"));
                }
                "type_definition" if is("declarator") => return whole("type"),
                "for_range_loop" if is("declarator") => return self.local(up, "variable"),
                _ => break,
            }
            let Some(next) = up.parent() else { break };
            (at, up) = (up, next);
        }
        self.after(n).unwrap_or(Role::Plain)
    }
}

// ---------------------------------------------------------------- the definition

/// What's being looked for.
#[derive(Clone, Debug)]
enum Def {
    /// A place in a file here (or a library's source).
    At { path: PathBuf, row: usize, byte: usize, role: Role, module: bool },
    /// JavaScript from a package: (package, the name it exports).
    Package(String, String),
    /// Couldn't be told: every place the name stands on its own is possible.
    Unknown,
}

fn real(p: &Path) -> PathBuf {
    crate::system::canonical(&p).unwrap_or_else(|_| p.to_path_buf())
}

/// A file being read, with what's worked out about it once.
struct File<'a> {
    path: &'a Path,
    real: PathBuf,
    parsed: Parsed,
    buf: Buffer,
    root: Option<PathBuf>,
}

impl File<'_> {
    fn char_of(&self, byte: usize) -> usize {
        self.buf.rope.byte_to_char(byte)
    }

    /// Where go to definition goes from `byte`.
    fn goes(&self, byte: usize) -> Found {
        definition::find(&self.buf, self.char_of(byte), Some(self.path), self.root.as_deref())
    }

    fn row(&self, byte: usize) -> usize {
        self.buf.rope.byte_to_line(byte)
    }

    /// JavaScript: whether it imports or exports (else its names are the page's).
    fn is_module(&self) -> bool {
        Regex::new(r"(?m)^\s*(?:import|export)\b|\brequire\(|\bmodule\.exports\b|\bexports\.").expect("a fixed pattern").is_match(&self.parsed.text)
    }

    /// The type a local name was given: `const s = new Shelf()`, `s: Shelf`, `Shelf s`… None when it
    /// isn't written, or written two ways.
    fn type_of(&self, name: &str) -> Option<String> {
        let n = regex::escape(name);
        let patterns: &[String] = &match self.parsed.fam {
            Family::Js => vec![format!(r"(?:^|[^\w$.]){n}\s*[?!]?\s*:\s*(?:readonly\s+)?([A-Z][\w$]*)\s*(?:[,;)=|\n]|$)"), format!(r"(?:^|[^\w$]){n}\s*(?::[^=\n]+)?=\s*(?:await\s+)?new\s+([A-Za-z_$][\w$]*)")],
            Family::Rust => vec![
                format!(r"\b{n}\s*:\s*&?\s*(?:'\w+\s+)?(?:mut\s+)?(?:(?:Arc|Rc|Box)<\s*)?(?:\w+::)*([A-Z]\w*)"),
                format!(r"\blet\s+(?:mut\s+)?{n}\s*=\s*(?:\w+::)*([A-Z]\w*)\s*(?:::\s*(?:new|default|from|open|load|with_\w+)\s*\(|\{{)"),
            ],
            Family::Java => vec![format!(r"\b([A-Z]\w*)(?:<[^;=(){{}}]*>)?\s+{n}\s*[=;,):]"), format!(r"\bvar\s+{n}\s*=\s*new\s+([A-Z]\w*)")],
            Family::C => vec![format!(r"\b(?:struct\s+|class\s+)?([A-Za-z_]\w*)\s*[*&]*\s+[*&]*{n}\s*[=;,)({{\[]")],
        };
        let mut found: Option<String> = None;
        for p in patterns {
            let Ok(re) = Regex::new(p) else { continue };
            for c in re.captures_iter(&self.parsed.text) {
                let t = c[1].to_string();
                if matches!(t.as_str(), "return" | "else" | "new" | "delete" | "throw" | "case" | "auto" | "const" | "goto" | "typename" | "Self") {
                    continue;
                }
                match &found {
                    Some(f) if *f != t => return None,
                    _ => found = Some(t),
                }
            }
        }
        found
    }
}

/// An import of a JavaScript file: `local` here, `imported` from `spec`.
fn binding(text: &str, local: &str) -> Option<definition::Binding> {
    definition::imports(text).into_iter().find(|b| b.local == local)
}

/// A package's name: not a path, and not one of the project's own aliases.
fn from_package(spec: &str, file: &Path, root: Option<&Path>) -> bool {
    !spec.starts_with('.') && definition::resolve_module(spec, file, root).is_none_or(|p| p.components().any(|c| c.as_os_str() == "node_modules"))
}

/// The innermost declaration of the name that `spot` sees in its own file.
fn sees<'a>(spots: &'a [Spot], spot: &Spot) -> Option<&'a Spot> {
    spots
        .iter()
        .filter_map(|s| match &s.role {
            Role::Decl { scope, .. } if scope.0 <= spot.byte && spot.end <= scope.1 => Some((scope.1 - scope.0, s)),
            Role::Import if s.byte != spot.byte => Some((usize::MAX, s)),
            _ => None,
        })
        .min_by_key(|(size, _)| *size)
        .map(|(_, s)| s)
}

fn definition_of(f: &File, spots: &[Spot], spot: &Spot, name: &str, ask: &Ask) -> Def {
    let here = |s: &Spot| Def::At { path: f.real.clone(), row: f.row(s.byte), byte: s.byte, role: s.role.clone(), module: f.is_module() };
    match &spot.role {
        Role::Decl { .. } | Role::Member { .. } => return here(spot),
        Role::Plain => {
            if let Some(d) = sees(spots, spot).filter(|d| matches!(d.role, Role::Decl { .. })) {
                return here(d);
            }
            // A method called by its name alone, in its own class (Java, C++).
            if matches!(f.parsed.fam, Family::Java | Family::C)
                && let Some(m) = spots.iter().find(|s| matches!(&s.role, Role::Member { of, .. } if of.is_some() && *of == spot.inside))
            {
                return here(m);
            }
        }
        Role::Of { of: Some(of), .. } if matches!(of.as_str(), "this" | "self" | "Self") || spots.iter().any(|s| matches!(&s.role, Role::Member { of: o, .. } if o.as_deref() == Some(of))) => {
            let class = if matches!(of.as_str(), "this" | "self" | "Self") { spot.inside.clone() } else { Some(of.clone()) };
            if let Some(m) = spots.iter().find(|s| matches!(&s.role, Role::Member { of, .. } if of.is_some() && *of == class)) {
                return here(m);
            }
        }
        _ => {}
    }
    if f.parsed.fam == Family::Js
        && let Some(b) = binding(&f.parsed.text, match &spot.role {
            Role::Of { of: Some(of), .. } => of,
            _ => name,
        })
        && from_package(&b.spec, f.path, f.root.as_deref())
    {
        let exported = if matches!(spot.role, Role::Of { .. }) { name.to_string() } else { b.imported };
        return Def::Package(b.spec, exported);
    }
    let target = match f.goes(spot.byte) {
        Found::At(t) => Some(t),
        Found::Nothing => None,
        // A member whose type isn't known: its class can't be told, unless only one has it.
        Found::Search(_) if matches!(spot.role, Role::Of { colons: false, .. }) => None,
        Found::Search(n) => ask.roots.iter().find_map(|r| definition::search_project(r, &n, Some(f.path), f.parsed.fam == Family::Js)),
    };
    target.and_then(|t| at_target(&t, name)).unwrap_or(Def::Unknown)
}

/// The definition at `t`, as its own file says what it is.
fn at_target(t: &Target, name: &str) -> Option<Def> {
    let text = std::fs::read_to_string(&t.path).ok()?;
    let parsed = parse(&t.path, text)?;
    let buf = Buffer::new(&parsed.text);
    let spots = parsed.spots(name);
    let declares = |s: &&Spot| matches!(s.role, Role::Decl { .. } | Role::Member { .. });
    let on_row = |s: &&Spot| buf.rope.byte_to_line(s.byte) == t.row;
    let s = spots.iter().filter(declares).find(on_row).or_else(|| spots.iter().find(on_row))?.clone();
    let f = File { path: &t.path, real: real(&t.path), parsed, buf, root: None };
    Some(Def::At { path: f.real.clone(), row: t.row, byte: s.byte, role: s.role, module: f.is_module() })
}

/// Whether the name at `pos` (in characters) is being declared there: a jump to its definition
/// would stay in place.
pub fn declared_at(buf: &Buffer, pos: usize, file: &Path) -> bool {
    let Some(definition::Hit::Name(name, range)) = definition::hit_at(buf, pos) else { return false };
    if family(file).is_none() || buf.rope.len_bytes() as u64 > MAX_SIZE {
        return false;
    }
    let byte = buf.rope.char_to_byte(range.start);
    parse(file, buf.text()).is_some_and(|p| p.spots(&name).iter().any(|s| s.byte == byte && matches!(s.role, Role::Decl { .. } | Role::Member { .. })))
}

// ---------------------------------------------------------------- the search

/// The usages of the name at the cursor. `stop` ends it early (another search took its place).
pub fn find(ask: &Ask, stop: &AtomicBool, progress: &AtomicUsize) -> Result<Usages, String> {
    let root = ask.roots.iter().filter(|r| ask.file.starts_with(r)).max_by_key(|r| r.components().count()).cloned();
    let buf = Buffer::new(&ask.text);
    let Some(definition::Hit::Name(name, range)) = definition::hit_at(&buf, ask.pos) else { return Err("Put the cursor on a name first".into()) };
    let Some((fam, _)) = family(&ask.file) else { return Err("Find usages works in JavaScript, TypeScript, Java, Rust, C and C++ files".into()) };
    let parsed = parse(&ask.file, buf.text()).ok_or("This file couldn't be read")?;
    let f = File { path: &ask.file, real: real(&ask.file), parsed, buf, root };
    let byte = f.buf.rope.char_to_byte(range.start);
    let spots = f.parsed.spots(&name);
    let Some(spot) = spots.iter().find(|s| s.byte == byte).cloned() else { return Err(format!("\"{name}\" here is text, not a name in the code")) };
    // An import's name leads to what it imports; `B` of `A as B`, to A.
    let mut name = name;
    let def = if fam == Family::Js
        && matches!(spot.role, Role::Plain | Role::Import)
        && let Some(b) = binding(&f.parsed.text, &name).filter(|b| b.imported != name && b.imported != "*" && b.imported != "default" && !from_package(&b.spec, f.path, f.root.as_deref()))
        && let Found::At(t) = f.goes(byte)
        && let Some(def) = at_target(&t, &b.imported)
    {
        name = b.imported;
        def
    } else {
        definition_of(&f, &spots, &spot, &name, ask)
    };
    let (def, name) = match def {
        // The default export of a file goes by the name it has there.
        Def::Unknown if fam == Family::Js => match f.goes(byte) {
            Found::At(t) => named_at(&t).and_then(|n| at_target(&t, &n).map(|d| (d, n))).unwrap_or((Def::Unknown, name)),
            _ => (Def::Unknown, name),
        },
        d => (d, name),
    };
    drop(f);

    let default_of = match &def {
        Def::At { path, .. } if fam == Family::Js => std::fs::read_to_string(path).ok().filter(|t| exports_as_default(t, &name)).map(|_| path.clone()),
        _ => None,
    };
    let mut files = files(&ask.roots, fam);
    // (Its own file counts wherever it is: a hidden folder, a dependency's source.)
    if !files.contains(&ask.file) {
        files.push(ask.file.clone());
    }
    let (next, out, others) = (AtomicUsize::new(0), Mutex::new(Vec::new()), AtomicUsize::new(0));
    let search = Search { ask, def: &def, name: &name, fam, default_of: default_of.as_deref() };
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get()).clamp(2, 8) - 1;
    std::thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(|| {
                while let Some(path) = files.get(next.fetch_add(1, Ordering::Relaxed)) {
                    if stop.load(Ordering::Relaxed) || out.lock().expect("no panic holds it").len() > MAX_USAGES {
                        break;
                    }
                    let (found, defs) = search.file(path);
                    others.fetch_add(defs, Ordering::Relaxed);
                    if !found.is_empty() {
                        out.lock().expect("no panic holds it").extend(found);
                    }
                    progress.fetch_add(1, Ordering::Relaxed);
                }
            });
        }
    });
    if stop.load(Ordering::Relaxed) {
        return Err(String::new());
    }
    let mut list = out.into_inner().expect("no panic holds it");
    // C: a function several files define is only surely this one where it's declared or included.
    if others.load(Ordering::Relaxed) == 0 {
        list.iter_mut().filter(|(_, sure_if_only)| *sure_if_only).for_each(|(u, _)| u.kind = Kind::Use);
    }
    let mut list: Vec<Usage> = list.into_iter().map(|(u, _)| u).collect();
    let home = match &def {
        Def::At { path, .. } => Some(path.clone()),
        _ => None,
    };
    list.sort_by(|a, b| (a.kind, home.as_ref() != Some(&real(&a.path)), &a.path, a.row, a.cols.start).cmp(&(b.kind, home.as_ref() != Some(&real(&b.path)), &b.path, b.row, b.cols.start)));
    list.dedup();
    let capped = list.len() > MAX_USAGES;
    list.truncate(MAX_USAGES);
    let (what, definition) = match &def {
        Def::At { path, row, byte, role, .. } => {
            let what = match role {
                Role::Decl { what, .. } => what.to_string(),
                Role::Member { of: Some(of), what } => format!("{what} of {of}"),
                Role::Member { what, .. } => what.to_string(),
                _ => String::new(),
            };
            // As the project knows the file, when it's one of its own.
            let path = files.iter().find(|f| real(f) == *path).cloned().unwrap_or_else(|| path.clone());
            let text = ask.unsaved.get(&path).cloned().or_else(|| std::fs::read_to_string(&path).ok()).unwrap_or_default();
            let col = text.get(..*byte).map_or(0, |t| t.rsplit('\n').next().unwrap_or("").chars().count());
            (what, Some(Target { path, row: *row, col }))
        }
        Def::Package(spec, _) => (format!("from {spec}"), None),
        Def::Unknown => (String::new(), None),
    };
    Ok(Usages { name, what, definition, list, capped })
}

/// The name declared at `t` (a default export's).
fn named_at(t: &Target) -> Option<String> {
    let text = std::fs::read_to_string(&t.path).ok()?;
    let line: Vec<char> = text.lines().nth(t.row)?.chars().collect();
    let name: String = line.get(t.col..)?.iter().take_while(|c| c.is_alphanumeric() || matches!(c, '_' | '$')).collect();
    (!name.is_empty() && !matches!(name.as_str(), "export" | "default" | "function" | "class" | "async")).then_some(name)
}

fn exports_as_default(text: &str, name: &str) -> bool {
    let n = regex::escape(name);
    Regex::new(&format!(r"\bexport\s+default\s+(?:async\s+)?(?:abstract\s+)?(?:function\*?\s+|class\s+)?{n}\b|\bexport\s*\{{[^}}]*\b{n}\s+as\s+default\b|\bmodule\.exports\s*=\s*{n}\b")).is_ok_and(|r| r.is_match(text))
}

/// The project's files of this kind of language: hidden folders, dependencies and build output left out.
fn files(roots: &[PathBuf], fam: Family) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack: Vec<PathBuf> = roots.iter().filter(|r| !roots.iter().any(|o| o != *r && r.starts_with(o))).cloned().collect();
    while let Some(dir) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        for e in rd.flatten() {
            let (p, name) = (e.path(), e.file_name().to_string_lossy().to_string());
            let Ok(ft) = e.file_type() else { continue };
            if ft.is_dir() {
                if !name.starts_with('.') && !matches!(name.as_str(), "node_modules" | "target" | "dist" | "build" | "out" | "coverage" | "Pods" | "vendor" | "__pycache__") {
                    stack.push(p);
                }
            } else if family(&p).is_some_and(|(f, _)| f == fam) && !name.contains(".min.") && e.metadata().is_ok_and(|m| m.len() <= MAX_SIZE) {
                out.push(p);
                if out.len() >= MAX_FILES {
                    return out;
                }
            }
        }
    }
    out.sort();
    out
}

struct Search<'a> {
    ask: &'a Ask,
    def: &'a Def,
    name: &'a str,
    fam: Family,
    /// JavaScript: the file whose default export it is (imported under any name).
    default_of: Option<&'a Path>,
}

impl Search<'_> {
    /// A file's usages (and whether each is only sure when nothing else has the name), and how
    /// many other definitions of the name it has.
    fn file(&self, path: &Path) -> (Vec<(Usage, bool)>, usize) {
        let none = (Vec::new(), 0);
        let Some(text) = self.ask.unsaved.get(path).cloned().or_else(|| std::fs::read_to_string(path).ok()) else { return none };
        // A default export's importers may give it another name: they name its file.
        let stem = self.default_of.and_then(|d| {
            let s = d.file_stem()?.to_str()?;
            if s == "index" { d.parent()?.file_name()?.to_str() } else { Some(s.split('.').next().unwrap_or(s)) }
        });
        if !text.contains(self.name) && !stem.is_some_and(|s| text.contains(s)) {
            return none;
        }
        let root = self.ask.roots.iter().filter(|r| path.starts_with(r)).max_by_key(|r| r.components().count()).cloned();
        // (Line ends as the editor has them, so rows and columns are its own.)
        let buf = Buffer::new(&text.replace("\r\n", "\n"));
        let Some(parsed) = parse(path, buf.text()) else { return none };
        let f = File { path, real: real(path), parsed, buf, root };
        let spots = f.parsed.spots(self.name);
        let mut out = Vec::new();
        let mut imports: HashMap<String, bool> = HashMap::new();
        let mut others = 0;
        for s in &spots {
            if !self.is_def(&f, s) && matches!(&s.role, Role::Decl { top: true, what, .. } if *what != "variable" || self.fam == Family::C) {
                others += 1;
            }
            if let Some((kind, if_only)) = self.judge(&f, &spots, s, &mut imports) {
                out.push((usage(&f, s, kind), if_only));
            }
        }
        // The names it goes by here: `import { Shelf as S }`, `use shelf::Shelf as S`, any name for
        // a default export.
        for alias in self.aliases(&f, &spots) {
            let named = f.parsed.spots(&alias);
            for s in &named {
                match &s.role {
                    Role::Import => out.push((usage(&f, s, Kind::Import), false)),
                    Role::Plain if sees(&named, s).is_none_or(|d| matches!(d.role, Role::Import | Role::Decl { top: true, .. })) => out.push((usage(&f, s, Kind::Use), false)),
                    _ => {}
                }
            }
        }
        (out, others)
    }

    fn is_def(&self, f: &File, s: &Spot) -> bool {
        matches!(self.def, Def::At { path, byte, .. } if *path == f.real && *byte == s.byte)
    }

    fn aliases(&self, f: &File, spots: &[Spot]) -> Vec<String> {
        match self.fam {
            Family::Js => {
                let mut out: Vec<String> = definition::imports(&f.parsed.text)
                    .into_iter()
                    .filter(|b| b.local != self.name && (b.imported == self.name || b.imported == "default") && self.js_import(f, &b.spec, &b.imported))
                    .map(|b| b.local)
                    .collect();
                out.dedup();
                out
            }
            Family::Rust => Regex::new(&format!(r"\b{}\s+as\s+([A-Za-z_]\w*)", regex::escape(self.name)))
                .map(|r| r.captures_iter(&f.parsed.text).filter(|c| spots.iter().any(|s| s.role == Role::Import && s.byte == c.get(0).map_or(0, |m| m.start()) && self.goes_there(f, s))).map(|c| c[1].to_string()).filter(|a| a != "_").collect())
                .unwrap_or_default(),
            _ => Vec::new(),
        }
    }

    /// Whether `imported` of the module `spec`, from `f`, is the definition.
    fn js_import(&self, f: &File, spec: &str, imported: &str) -> bool {
        match self.def {
            Def::Package(s, n) => s == spec && n == imported,
            Def::At { .. } => definition::resolve_module(spec, f.path, f.root.as_deref()).and_then(|m| definition::export_in(&m, imported, f.root.as_deref(), 0)).is_some_and(|t| self.is_target(&t)),
            Def::Unknown => false,
        }
    }

    fn is_target(&self, t: &Target) -> bool {
        matches!(self.def, Def::At { path, row, .. } if *row == t.row && real(&t.path) == *path)
    }

    fn goes_there(&self, f: &File, s: &Spot) -> bool {
        matches!(f.goes(s.byte), Found::At(t) if self.is_target(&t))
    }

    /// Whether `s` is a usage, and of what kind (true: only sure if nothing else has the name).
    fn judge(&self, f: &File, spots: &[Spot], s: &Spot, imports: &mut HashMap<String, bool>) -> Option<(Kind, bool)> {
        let sure = |k| Some((k, false));
        let (def_file, def_byte, def_role, def_module) = match self.def {
            Def::At { path, byte, role, module, .. } => (path, *byte, role, *module),
            Def::Package(..) => {
                return match &s.role {
                    Role::Import => self.import_here(f, s).then_some((Kind::Import, false)),
                    Role::Plain => sees(spots, s).filter(|d| d.role == Role::Import && self.import_here(f, d)).and(sure(Kind::Use)),
                    // `React.useState`.
                    Role::Of { of: Some(of), .. } => {
                        let Def::Package(spec, name) = self.def else { return None };
                        binding(&f.parsed.text, of).filter(|b| b.spec == *spec && matches!(b.imported.as_str(), "*" | "default") && name == self.name).and(sure(Kind::Use))
                    }
                    _ => None,
                };
            }
            // Nothing to compare with: each place that isn't a local one's own.
            Def::Unknown => {
                return match &s.role {
                    Role::Import => sure(Kind::Import),
                    Role::Of { .. } => sure(Kind::Possible),
                    Role::Plain if sees(spots, s).is_none_or(|d| d.role == Role::Import) => sure(Kind::Possible),
                    _ => None,
                };
            }
        };
        if *def_file == f.real && def_byte == s.byte {
            return None;
        }
        let member_of = match def_role {
            Role::Member { of, .. } => Some(of.as_deref()),
            _ => None,
        };
        match &s.role {
            Role::Decl { .. } | Role::Member { .. } | Role::Nothing => None,
            // A header's declaration of it: a function of that name, or that class's method.
            Role::Proto { of } => match member_of {
                Some(class) => (of.is_some() && of.as_deref() == class).then_some((Kind::Import, false)),
                None => (of.is_none() && matches!(def_role, Role::Decl { top: true, .. })).then_some((Kind::Import, false)),
            },
            Role::Import => {
                if member_of.is_some() && self.fam == Family::Js {
                    return None;
                }
                let there = match self.fam {
                    Family::Js => self.import_here(f, s),
                    _ => self.goes_there(f, s),
                };
                there.then_some((Kind::Import, false))
            }
            Role::Key { of } => {
                let class = member_of?;
                match of {
                    Some(t) => (Some(t.as_str()) == class).then_some((Kind::Use, false)),
                    None => sure(Kind::Possible),
                }
            }
            Role::Plain => self.plain(f, spots, s, member_of, def_module, imports),
            Role::Of { of, colons } => match member_of {
                Some(class) => self.member(f, s, of.as_deref(), *colons, class),
                // `books::load()`, `api.load()`: a module's, or not this one at all.
                None => match self.fam {
                    Family::C if *colons => sure(Kind::Use),
                    Family::Rust if !*colons => None,
                    // (The same thing before it leads to the same place, all over the file.)
                    _ => {
                        let key = format!("{} {}", if *colons { "::" } else { "." }, of.as_deref().unwrap_or(""));
                        let there = if of.is_some() { *imports.entry(key).or_insert_with(|| self.goes_there(f, s)) } else { self.goes_there(f, s) };
                        if there {
                            return sure(Kind::Use);
                        }
                        // A path that can't be followed, through the module's own name.
                        let module = std::path::Path::new(def_file).file_stem().and_then(|s| s.to_str()).unwrap_or("");
                        (self.fam == Family::Rust && of.as_deref() == Some(module) && matches!(f.goes(s.byte), Found::Search(_) | Found::Nothing)).then_some((Kind::Possible, false))
                    }
                },
            },
        }
    }

    /// JavaScript: whether the import `s` is in brings in the definition.
    fn import_here(&self, f: &File, s: &Spot) -> bool {
        let text = &f.parsed.text;
        // The statement's module: what's quoted after it.
        let after = &text[s.end..];
        let Some(spec) = Regex::new(r#"^[^;'"]*?(?:\bfrom\s*|\brequire\(\s*)['"]([^'"]+)['"]"#).expect("a fixed pattern").captures(after).map(|c| c[1].to_string()) else { return false };
        let line_before = text[..s.byte].trim_end();
        // In braces it's that name; before them, the default; after `* as`, all of it.
        let open = line_before.rfind(['{', '}', ';']).is_some_and(|i| line_before[i..].starts_with('{'));
        let imported = if open { self.name } else if line_before.ends_with(" as") { return false } else { "default" };
        self.js_import(f, &spec, imported)
    }

    fn plain(&self, f: &File, spots: &[Spot], s: &Spot, member_of: Option<Option<&str>>, def_module: bool, imports: &mut HashMap<String, bool>) -> Option<(Kind, bool)> {
        let sure = |k| Some((k, false));
        let Def::At { path, role, .. } = self.def else { return None };
        if let Some(d) = sees(spots, s) {
            if self.is_def(f, d) {
                return sure(Kind::Use);
            }
            match &d.role {
                Role::Decl { top: false, .. } => return None,
                // Its own file's: another thing of the same name (in C, maybe the same one's).
                Role::Decl { what, .. } if self.fam != Family::Java || *what != "variable" => return None,
                Role::Import => {
                    let there = *imports.entry(d.byte.to_string()).or_insert_with(|| if self.fam == Family::Js { self.import_here(f, d) } else { self.goes_there(f, d) });
                    return there.then_some((Kind::Use, false));
                }
                _ => {}
            }
        }
        if let Some(class) = member_of {
            return match self.fam {
                // In its own class, a member goes by its name alone.
                Family::Java | Family::C if class.is_some() && s.inside.as_deref() == class => sure(Kind::Use),
                // A shorthand: `Book { title }`, `{ title }`.
                Family::Rust | Family::Java => self.goes_there(f, s).then_some((Kind::Use, false)),
                // A class that extends it may call it so too.
                Family::C if s.inside.is_some() && matches!(role, Role::Member { what: "method", .. }) => sure(Kind::Possible),
                _ => None,
            };
        }
        // Neither declared nor imported here.
        let key = format!("plain {}", s.inside.as_deref().unwrap_or(""));
        let there = *imports.entry(key).or_insert_with(|| self.fam != Family::Js && self.goes_there(f, s));
        if there {
            return sure(Kind::Use);
        }
        match self.fam {
            // Two scripts of a page (or a file of types) share their names; modules don't.
            Family::Js => (!def_module && !f.is_module()).then_some((Kind::Use, false)),
            // A function of another file, declared or not where it's called.
            Family::C => Some((Kind::Possible, true)),
            // Rust macros, and names a glob we can't follow may bring in.
            Family::Rust => (matches!(role, Role::Decl { what: "macro", .. }) || *path == f.real || f.parsed.text.contains("::*") && matches!(f.goes(s.byte), Found::Search(_))).then_some((Kind::Possible, false)),
            Family::Java => None,
        }
    }

    /// `of.name`: whether that's `class`'s.
    fn member(&self, f: &File, s: &Spot, of: Option<&str>, colons: bool, class: Option<&str>) -> Option<(Kind, bool)> {
        let sure = |k| Some((k, false));
        let Some(of) = of else { return sure(Kind::Possible) };
        let own = matches!(of, "this" | "self" | "Self");
        let known = if own { s.inside.clone() } else if Some(of) == class { Some(of.to_string()) } else if self.fam == Family::Rust && of.starts_with(char::is_uppercase) { Some(of.to_string()) } else { f.type_of(of) };
        if known.is_some() && known.as_deref() == class {
            return sure(Kind::Use);
        }
        if self.fam != Family::C {
            match f.goes(s.byte) {
                Found::At(t) if self.is_target(&t) => return sure(Kind::Use),
                Found::At(_) if self.fam != Family::Rust => return None,
                _ => {}
            }
        }
        // Rust types don't extend each other: another type's isn't this one's (a trait's may be).
        let of_trait = matches!(self.def, Def::At { path, .. } if Regex::new(&format!(r"\btrait\s+{}\b", regex::escape(class.unwrap_or("")))).is_ok_and(|r| std::fs::read_to_string(path).is_ok_and(|t| r.is_match(&t))));
        if self.fam == Family::Rust && !of_trait && (known.is_some() || colons) {
            return None;
        }
        sure(Kind::Possible)
    }
}

fn usage(f: &File, s: &Spot, kind: Kind) -> Usage {
    let row = f.row(s.byte);
    let start = f.char_of(s.byte) - f.buf.rope.line_to_char(row);
    let len = f.char_of(s.end) - f.char_of(s.byte);
    let whole: Vec<char> = f.buf.line(row).chars().collect();
    let indent = whole.iter().take_while(|c| c.is_whitespace()).count();
    // A long line is cut around the name.
    let from = if start > indent + 120 { start - 60 } else { indent };
    let line: String = whole[from..].iter().take(240).map(|c| if *c == '\t' { ' ' } else { *c }).collect();
    Usage { path: f.path.to_path_buf(), row, cols: start..start + len, line: line.trim_end().to_string(), at: start - from..start - from + len, kind }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Project(PathBuf);
    impl Drop for Project {
        fn drop(&mut self) {
            std::fs::remove_dir_all(&self.0).ok();
        }
    }

    fn project(name: &str, files: &[(&str, &str)]) -> Project {
        let d = std::env::temp_dir().join(format!("oskl-usages-{name}-{}", std::process::id()));
        std::fs::remove_dir_all(&d).ok();
        for (p, t) in files {
            let p = d.join(p);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, t).unwrap();
        }
        Project(d)
    }

    impl Project {
        /// The usages of what's at the `nth` `needle` of `file`, as "file:line kind" (lines from 1).
        fn of(&self, file: &str, needle: &str, nth: usize) -> (Usages, Vec<String>) {
            let file = self.0.join(file);
            let text = std::fs::read_to_string(&file).unwrap();
            let byte = text.match_indices(needle).nth(nth).unwrap_or_else(|| panic!("{needle} #{nth}")).0;
            let ask = Ask { pos: text[..byte].chars().count(), text, file, roots: vec![self.0.clone()], unsaved: HashMap::new() };
            let u = find(&ask, &AtomicBool::new(false), &AtomicUsize::new(0)).unwrap();
            let mut list: Vec<String> = u.list.iter().map(|x| format!("{}:{} {}", crate::system::slashed(x.path.strip_prefix(&self.0).unwrap()), x.row + 1, match x.kind { Kind::Use => "use", Kind::Import => "import", Kind::Possible => "possible" })).collect();
            for x in &u.list {
                assert!(x.line.chars().skip(x.at.start).take(x.at.len()).collect::<String>().chars().all(|c| c.is_alphanumeric() || c == '_'), "marked in its line: {x:?}");
            }
            list.sort();
            (u, list)
        }
    }

    #[test]
    fn typescript_functions_through_imports_aliases_and_reexports() {
        let p = project("ts", &[
            ("src/money.ts", "// format money\nexport function format(n: number) {\n  return `${n} format`;\n}\nexport const twice = (n: number) => format(n) + format(n);\n"),
            ("src/index.ts", "export { format } from './money';\nexport * from './dates';\n"),
            ("src/dates.ts", "export function format2() {}\nfunction format(d: Date) { return d; }\nformat(new Date());\n"),
            ("src/a.ts", "import { format } from './money';\nconst s = 'format';\nformat(1);\nfunction inner(format: string) {\n  return format;\n}\nconst o = { format };\n"),
            ("src/b.tsx", "import { format as fmt } from './index';\nexport const B = () => <p title=\"format\">{fmt(2)}</p>;\nexport default function format() {}\n"),
            ("src/c.ts", "import * as money from './money';\nmoney.format(3);\nother.format(4);\n"),
            ("node_modules/x/index.ts", "export function format() {}\n"),
        ]);
        let (u, list) = p.of("src/money.ts", "format(n: number)", 0);
        assert_eq!((u.name.as_str(), u.what.as_str(), u.definition.map(|t| (t.row, t.col))), ("format", "function", Some((1, 16))));
        let want = ["src/a.ts:1 import", "src/a.ts:3 use", "src/a.ts:7 use", "src/b.tsx:1 import", "src/b.tsx:2 use", "src/c.ts:2 use", "src/index.ts:1 import", "src/money.ts:5 use", "src/money.ts:5 use"];
        assert_eq!(list, want);
        // The same from a use, from an import, and from an alias.
        assert_eq!(p.of("src/a.ts", "format(1)", 0).1, want);
        assert_eq!(p.of("src/a.ts", "format }", 0).1, want);
        assert_eq!(p.of("src/b.tsx", "fmt(2)", 0).1, want);
        // A local's own.
        assert_eq!(p.of("src/a.ts", "format: string", 0).1, ["src/a.ts:5 use"]);
        assert_eq!(p.of("src/dates.ts", "format(d", 0).1, ["src/dates.ts:3 use"]);
    }

    #[test]
    fn typescript_components_types_and_defaults_under_any_name() {
        let p = project("tsx", &[
            ("tsconfig.json", r#"{ "compilerOptions": { "paths": { "@/*": ["./src/*"] } } }"#),
            ("src/ui/Card.tsx", "interface Props { title: string }\nexport default function Card(props: Props) {\n  return <p>{props.title}</p>;\n}\n"),
            ("src/ui/Shelf.tsx", "import Tile from '@/ui/Card';\nimport { useState } from 'react';\nexport const Shelf = () => {\n  const [n] = useState(0);\n  return <Tile title=\"Card\" />;\n};\n"),
            ("src/app.tsx", "import Card from './ui/Card';\nimport React, { useState } from 'react';\nexport const App = () => { React.useState(1); useState(2); return <Card title=\"a\"></Card>; };\n"),
        ]);
        assert_eq!(p.of("src/ui/Card.tsx", "Card(props", 0).1, ["src/app.tsx:1 import", "src/app.tsx:3 use", "src/app.tsx:3 use", "src/ui/Shelf.tsx:1 import", "src/ui/Shelf.tsx:5 use"]);
        assert_eq!(p.of("src/ui/Card.tsx", "Props {", 0).1, ["src/ui/Card.tsx:2 use"]);
        // From a package: everywhere it's imported from there.
        let (u, list) = p.of("src/app.tsx", "useState(2)", 0);
        assert_eq!(u.what, "from react");
        assert_eq!(list, ["src/app.tsx:2 import", "src/app.tsx:3 use", "src/app.tsx:3 use", "src/ui/Shelf.tsx:2 import", "src/ui/Shelf.tsx:4 use"]);
    }

    #[test]
    fn typescript_methods_by_their_class_and_the_rest_apart() {
        let p = project("tsm", &[
            ("src/repo.ts", "export class Repo {\n  save(x: string) {}\n  all() { this.save('a'); }\n}\nexport class Other {\n  save() {}\n  go() { this.save(); }\n}\n"),
            ("src/use.ts", "import { Repo, Other } from './repo';\nconst r = new Repo();\nr.save('b');\nfunction f(q: Repo, o: Other, u) {\n  q.save('c');\n  u.save('d');\n}\nclass S {\n  constructor(private readonly repo: Repo) {}\n  run() { this.repo.save('e'); }\n}\nsave();\n"),
        ]);
        let (u, list) = p.of("src/repo.ts", "save(x", 0);
        assert_eq!(u.what, "method of Repo");
        assert_eq!(list, ["src/repo.ts:3 use", "src/use.ts:10 use", "src/use.ts:3 use", "src/use.ts:5 use", "src/use.ts:6 possible"]);
        assert_eq!(p.of("src/repo.ts", "Repo {", 0).1, ["src/use.ts:1 import", "src/use.ts:2 use", "src/use.ts:4 use", "src/use.ts:9 use"]);
    }

    #[test]
    fn rust_items_methods_and_macros() {
        let p = project("rs", &[
            ("Cargo.toml", "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2024\"\n"),
            ("src/main.rs", "mod shelf;\nmod other;\nuse shelf::{Shelf, load as read};\n\nfn main() {\n    let s = Shelf::new();\n    s.add(1);\n    read();\n    shelf::load();\n    println!(\"load {}\", shelf::load());\n    let load = 3;\n    dbg!(load);\n}\n"),
            ("src/shelf.rs", "/// load\npub fn load() {}\n\n#[derive(Clone)]\npub struct Shelf {\n    pub size: usize,\n}\n\nimpl Shelf {\n    pub fn new() -> Self {\n        load();\n        Self { size: 0 }\n    }\n    pub fn add(&self, n: usize) {\n        let _ = self.size + n;\n        self.add(n);\n    }\n}\n"),
            ("src/other.rs", "use crate::shelf::Shelf;\npub struct Bag;\nimpl Bag {\n    pub fn add(&self) {}\n    fn go(&self, s: &Shelf, x: impl Fn()) {\n        self.add();\n        s.add(2);\n        thing().add(3);\n        let Shelf { size } = s;\n        Bag.add();\n    }\n}\nfn load() {}\nfn b() { load(); }\n"),
        ]);
        assert_eq!(p.of("src/shelf.rs", "load() {}", 0).1, ["src/main.rs:10 use", "src/main.rs:3 import", "src/main.rs:8 use", "src/main.rs:9 use", "src/shelf.rs:11 use"]);
        assert_eq!(p.of("src/shelf.rs", "Shelf {", 0).1, ["src/main.rs:3 import", "src/main.rs:6 use", "src/other.rs:1 import", "src/other.rs:5 use", "src/other.rs:9 use", "src/shelf.rs:9 use"]);
        let (u, list) = p.of("src/shelf.rs", "add(&self", 0);
        assert_eq!(u.what, "method of Shelf");
        assert_eq!(list, ["src/main.rs:7 use", "src/other.rs:7 use", "src/other.rs:8 possible", "src/shelf.rs:16 use"]);
        assert_eq!(p.of("src/main.rs", "load);", 0).1, ["src/main.rs:12 use"], "a local of that name");
    }

    #[test]
    fn rust_files_that_see_their_parents_names() {
        let p = project("rs2", &[
            ("Cargo.toml", "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2024\"\n"),
            ("src/main.rs", "mod git;\nmod view;\nfn main() {}\n"),
            ("src/git.rs", "#[path = \"git_more.rs\"]\npub mod more;\npub fn read() {}\n"),
            ("src/git_more.rs", "use super::*;\nfn a() { read(); more_of(1).read(); }\n"),
            ("src/view.rs", "use crate::git;\n#[path = \"peek.rs\"]\nmod peek;\nfn b() { git::read(); }\n"),
            ("src/peek.rs", "use super::*;\nfn c() { git::read(); io::read(); }\n"),
        ]);
        assert_eq!(p.of("src/git.rs", "read()", 0).1, ["src/git_more.rs:2 use", "src/peek.rs:2 use", "src/view.rs:4 use"]);
    }

    #[test]
    fn java_classes_methods_and_static_imports() {
        let p = project("java", &[
            ("src/main/java/shop/Order.java", "package shop;\n\npublic class Order {\n  static int count() { return 0; }\n  void ship() { count(); this.ship(); }\n  Order copy() { return new Order(); }\n}\n"),
            ("src/main/java/shop/Cart.java", "package shop;\n\nclass Cart {\n  // Order\n  Order last;\n  void run(Order o, Object x) {\n    o.ship();\n    x.ship();\n    Order.count();\n    int count = 1;\n    use(count);\n  }\n}\n"),
            ("src/main/java/web/Api.java", "package web;\n\nimport shop.Order;\nimport static shop.Order.count;\n\nclass Api {\n  String s = \"Order\";\n  Order get() { return null; }\n  int n() { return count(); }\n}\n"),
            ("src/main/java/web/Order.java", "package other;\npublic class Order { void ship() {} }\n"),
        ]);
        assert_eq!(
            p.of("src/main/java/shop/Order.java", "Order {", 0).1,
            ["src/main/java/shop/Cart.java:5 use", "src/main/java/shop/Cart.java:6 use", "src/main/java/shop/Cart.java:9 use", "src/main/java/shop/Order.java:6 use", "src/main/java/shop/Order.java:6 use", "src/main/java/web/Api.java:3 import", "src/main/java/web/Api.java:4 import", "src/main/java/web/Api.java:8 use"]
        );
        assert_eq!(p.of("src/main/java/shop/Order.java", "count()", 0).1, ["src/main/java/shop/Cart.java:9 use", "src/main/java/shop/Order.java:5 use", "src/main/java/web/Api.java:4 import", "src/main/java/web/Api.java:9 use"]);
        assert_eq!(p.of("src/main/java/shop/Order.java", "ship()", 0).1, ["src/main/java/shop/Cart.java:7 use", "src/main/java/shop/Cart.java:8 possible", "src/main/java/shop/Order.java:5 use"]);
    }

    #[test]
    fn c_and_cpp_functions_headers_and_methods() {
        let p = project("c", &[
            ("shelf.h", "#pragma once\nint shelf_add(int n);\nstruct Shelf { int size; };\n"),
            ("shelf.c", "#include \"shelf.h\"\n/* shelf_add */\nint shelf_add(int n) { return n; }\nstatic int twice(int n) { return shelf_add(n) * 2; }\n"),
            ("main.c", "#include \"shelf.h\"\nint main(void) {\n  struct Shelf s;\n  int size = 2;\n  s.size = size;\n  return shelf_add(1);\n}\n"),
        ]);
        assert_eq!(p.of("shelf.c", "shelf_add(int", 0).1, ["main.c:6 use", "shelf.c:4 use", "shelf.h:2 import"]);
        assert_eq!(p.of("shelf.h", "Shelf {", 0).1, ["main.c:3 use"]);
        let p = project("cpp", &[
            ("bag.hpp", "namespace shop {\nclass Bag {\n public:\n  void add(int n);\n  int total() const { return sum; }\n private:\n  int sum = 0;\n};\nclass Box { public: void add(int n) {} };\n}\n"),
            ("bag.cpp", "#include \"bag.hpp\"\nvoid shop::Bag::add(int n) {\n  sum += n;\n  this->add(n);\n}\n"),
            ("main.cpp", "#include \"bag.hpp\"\nint main() {\n  shop::Bag b;\n  b.add(1);\n  shop::Box x;\n  make()->add(2);\n  return b.total();\n}\n"),
        ]);
        assert_eq!(p.of("bag.hpp", "Bag {", 0).1, ["bag.cpp:2 use", "main.cpp:3 use"]);
        assert_eq!(p.of("bag.hpp", "total()", 0).1, ["main.cpp:7 use"]);
        let (_, list) = p.of("bag.cpp", "add(int", 0);
        assert!(list.contains(&"main.cpp:4 use".into()) && list.contains(&"bag.cpp:4 use".into()) && list.contains(&"main.cpp:6 possible".into()) && list.contains(&"bag.hpp:4 import".into()), "{list:?}");
    }

    #[test]
    fn unsaved_text_counts_and_what_is_not_a_name_says_so() {
        let p = project("unsaved", &[("a.ts", "export function go() {}\n"), ("b.ts", "import { go } from './a';\n")]);
        let ask = |text: &str, pos: usize, unsaved: &[(&str, &str)]| {
            let ask = Ask { text: text.into(), pos, file: p.0.join("a.ts"), roots: vec![p.0.clone()], unsaved: unsaved.iter().map(|(f, t)| (p.0.join(f), t.to_string())).collect() };
            find(&ask, &AtomicBool::new(false), &AtomicUsize::new(0))
        };
        let u = ask("export function go() {}\n", 16, &[("b.ts", "import { go } from './a';\ngo();\ngo();\n")]).unwrap();
        assert_eq!(u.list.len(), 3);
        assert!(ask("// go\n", 3, &[]).unwrap_err().contains("is text"));
        assert!(ask("  \n", 0, &[]).unwrap_err().contains("cursor on a name"));
    }
}
