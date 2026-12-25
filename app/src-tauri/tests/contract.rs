//! What the interface and the backend say to each other: the commands, the
//! events and every type in them, read from the Rust sources and compared
//! with `app/contract.json`. A change nobody meant to make fails here.
//!
//! A type is written with its own name only, so moving code to another module
//! or crate is no change. Everything this file cannot read is a failure and
//! never left out silently. After a change that is meant, run
//! `UPDATE_CONTRACT=1 cargo test -p gitgud-app --test contract` and commit
//! the file together with it.
//!
//! Not seen: what is inside a `String` (error messages, "staged"), what a
//! function named in `#[serde(default = "...")]` or a `Default` returns, and
//! whether an event is sent at the right moment.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

use serde_json::{json, Value};
use syn::ext::IdentExt;
use syn::parse::{ParseStream, Parser};
use syn::punctuated::Punctuated;
use syn::visit::{self, Visit};
use syn::{Attribute, Expr, Fields, Item, Lit, Meta, Pat, Token, Type};

/// Variables in an event whose type the source does not show, looked up by
/// hand: event, key, variable, type. Another key or variable is not covered
/// and has to be looked up again. Once the event is built from a typed enum,
/// the type comes from there and is compared with what was noted here.
const READ_BY_HAND: &[(&str, &str, &str, &str)] = &[("cli://open-repo", "path", "path", "String")];

/// Arguments Tauri fills in itself.
const INJECTED: &[&str] =
    &["State", "AppHandle", "Window", "WebviewWindow", "Webview", "Request", "CommandScope", "GlobalScope"];

/// Types from outside the workspace whose JSON is known.
const PLAIN: &[&str] = &[
    "String", "PathBuf", "bool", "char", "u8", "u16", "u32", "u64", "usize", "i8", "i16", "i32", "i64",
    "isize", "f32", "f64", "Option", "Result", "Vec", "HashMap", "BTreeMap", "HashSet", "BTreeSet", "Value",
];

/// Tauri's functions that send an event, and where its name is among the arguments.
const SENDERS: &[(&str, usize)] =
    &[("emit", 0), ("emit_str", 0), ("emit_filter", 0), ("emit_to", 1), ("emit_str_to", 1)];

// ---- the sources ----

/// One file or inline `mod`.
struct Module {
    krate: String,
    path: Vec<String>,
    file: String,
    /// Imported name -> full path.
    uses: HashMap<String, Vec<String>>,
    globs: Vec<Vec<String>>,
}

#[derive(Clone)]
enum Definition {
    Struct(syn::ItemStruct),
    Enum(syn::ItemEnum),
    Alias(syn::ItemType),
}

struct Def {
    name: String,
    module: usize,
    item: Definition,
}

/// An enum that knows the name and the payload of the event it stands for.
struct EventEnum {
    def: usize,
    name: syn::ImplItemFn,
    payload: syn::ImplItemFn,
    module: usize,
}

#[derive(Default)]
struct Code {
    modules: Vec<Module>,
    items: Vec<(usize, Item)>,
    defs: Vec<Def>,
    /// Text constants: name, module, value.
    texts: Vec<(String, usize, String)>,
    functions: Vec<(usize, syn::Signature)>,
    /// Types with a hand-written `Serialize` or `Deserialize`.
    by_hand: HashSet<String>,
}

/// Whether the code is part of the Windows program. Tests are not.
fn active(attrs: &[Attribute]) -> bool {
    fn holds(meta: &Meta) -> bool {
        let inner = |list: &syn::MetaList| {
            list.parse_args_with(Punctuated::<Meta, Token![,]>::parse_terminated).unwrap_or_default()
        };
        match meta {
            Meta::Path(path) => !path.is_ident("test") && !path.is_ident("unix"),
            Meta::List(list) if list.path.is_ident("not") => !inner(list).iter().any(holds),
            Meta::List(list) if list.path.is_ident("any") => inner(list).iter().any(holds),
            Meta::List(list) => inner(list).iter().all(holds),
            Meta::NameValue(pair) if pair.path.is_ident("target_os") => {
                literal(&pair.value) == Some("windows".into())
            }
            Meta::NameValue(_) => true,
        }
    }
    attrs
        .iter()
        .filter(|attr| attr.path().is_ident("cfg"))
        .all(|attr| attr.parse_args().is_ok_and(|m| holds(&m)))
}

fn attributes(item: &Item) -> &[Attribute] {
    match item {
        Item::Const(i) => &i.attrs,
        Item::Enum(i) => &i.attrs,
        Item::Fn(i) => &i.attrs,
        Item::Impl(i) => &i.attrs,
        Item::Macro(i) => &i.attrs,
        Item::Mod(i) => &i.attrs,
        Item::Static(i) => &i.attrs,
        Item::Struct(i) => &i.attrs,
        Item::Trait(i) => &i.attrs,
        Item::Type(i) => &i.attrs,
        Item::Use(i) => &i.attrs,
        _ => &[],
    }
}

fn literal(expr: &Expr) -> Option<String> {
    match expr {
        Expr::Lit(syn::ExprLit { lit: Lit::Str(text), .. }) => Some(text.value()),
        _ => None,
    }
}

fn segments(path: &syn::Path) -> Vec<String> {
    path.segments.iter().map(|segment| segment.ident.unraw().to_string()).collect()
}

fn last(path: &syn::Path) -> String {
    segments(path).pop().unwrap_or_default()
}

impl Code {
    /// `files`: path from the root of the workspace, and text.
    fn read(files: &[(String, String)]) -> Code {
        let mut code = Code::default();
        for (file, text) in files {
            let (folder, path) = file.split_once("/src/").expect("a file in src");
            let krate =
                if folder.starts_with("app/") { "gitgud_app" } else { folder.trim_start_matches("crates/") };
            let mut path: Vec<_> = path.trim_end_matches(".rs").split('/').map(String::from).collect();
            if path.last().is_some_and(|name| ["main", "lib", "mod"].contains(&name.as_str())) {
                path.pop();
            }
            let parsed = syn::parse_file(text).unwrap_or_else(|e| panic!("{file}: {e}"));
            code.unfold(parsed.items, krate.replace('-', "_"), path, file);
        }
        code
    }

    fn unfold(&mut self, items: Vec<Item>, krate: String, path: Vec<String>, file: &str) {
        let module = self.modules.len();
        self.modules.push(Module {
            krate: krate.clone(),
            path: path.clone(),
            file: file.into(),
            uses: HashMap::new(),
            globs: Vec::new(),
        });
        for mut item in items.into_iter().filter(|item| active(attributes(item))) {
            let mut define = |name: &syn::Ident, item| {
                self.defs.push(Def { name: name.unraw().to_string(), module, item });
            };
            match &mut item {
                Item::Mod(inner) => {
                    if let Some((_, items)) = inner.content.take() {
                        let path = path.iter().cloned().chain([inner.ident.to_string()]).collect();
                        self.unfold(items, krate.clone(), path, file);
                    }
                    continue;
                }
                Item::Struct(item) => define(&item.ident, Definition::Struct(item.clone())),
                Item::Enum(item) => define(&item.ident, Definition::Enum(item.clone())),
                Item::Type(item) => define(&item.ident, Definition::Alias(item.clone())),
                Item::Use(item) => imports(&item.tree, &mut Vec::new(), &mut self.modules[module]),
                Item::Const(syn::ItemConst { ident, expr, .. })
                | Item::Static(syn::ItemStatic { ident, expr, .. }) => {
                    self.texts.extend(literal(expr).map(|text| (ident.to_string(), module, text)));
                }
                Item::Fn(item) => self.functions.push((module, item.sig.clone())),
                Item::Impl(item) => {
                    item.items.retain(|item| !matches!(item, syn::ImplItem::Fn(f) if !active(&f.attrs)));
                    let functions = item.items.iter().filter_map(|item| match item {
                        syn::ImplItem::Fn(f) => Some((module, f.sig.clone())),
                        _ => None,
                    });
                    self.functions.extend(functions);
                    if let (Some((of, _)), Type::Path(name)) = (&item.trait_, &*item.self_ty) {
                        if ["Serialize", "Deserialize"].contains(&last(of).as_str()) {
                            self.by_hand.insert(last(&name.path));
                        }
                    }
                }
                _ => {}
            }
            self.items.push((module, item));
        }
    }

    fn file(&self, module: usize) -> &str {
        &self.modules[module].file
    }

    /// The definition a path in `module` means; None when it is not in the workspace.
    fn resolve(&self, module: usize, path: Vec<String>) -> Result<Option<usize>, String> {
        let here = &self.modules[module];
        let mut full = path;
        for _ in 0..8 {
            match here.uses.get(&full[0]) {
                Some(import) if *import != full[..1] => {
                    full = import.iter().chain(&full[1..]).cloned().collect();
                }
                _ => break,
            }
        }
        let name = full.last().expect("a name").as_str();
        let own = |m: &&Module| m.krate == here.krate;
        let krate_of = |root: &String| match root.as_str() {
            "crate" | "self" | "super" => Some(&here.krate),
            _ => {
                let krate = self.modules.iter().find(|m| m.krate == *root);
                krate
                    .or_else(|| self.modules.iter().filter(own).find(|m| m.path.contains(root)))
                    .map(|m| &m.krate)
            }
        };
        let mut hits: Vec<_> = (0..self.defs.len()).filter(|&i| self.defs[i].name == name).collect();
        // Keeps those in the wanted modules, or all if none is: names are also re-exported.
        let prefer = |hits: &mut Vec<usize>, wanted: &dyn Fn(usize) -> bool| {
            if hits.iter().any(|&i| wanted(self.defs[i].module)) {
                hits.retain(|&i| wanted(self.defs[i].module));
            }
        };
        if full.len() > 1 {
            let Some(krate) = krate_of(&full[0]) else { return Ok(None) };
            prefer(&mut hits, &|at| self.modules[at].krate == *krate);
            let roots = ["crate", "self", "super", krate];
            let path: Vec<_> = full[..full.len() - 1]
                .iter()
                .filter(|part| !roots.contains(&part.as_str()))
                .cloned()
                .collect();
            prefer(&mut hits, &|at| self.modules[at].path.ends_with(&path));
        } else if hits.iter().any(|&i| self.defs[i].module == module) {
            hits.retain(|&i| self.defs[i].module == module);
        } else if PLAIN.contains(&name) || INJECTED.contains(&name) {
            return Ok(None);
        } else {
            let globs: Vec<_> = here.globs.iter().filter_map(|glob| krate_of(&glob[0])).collect();
            prefer(&mut hits, &|at| globs.contains(&&self.modules[at].krate));
        }
        let Some(&first) = hits.first() else { return Ok(None) };
        let shape = |i| self.describe(i, &mut Vec::new());
        if hits.len() > 1 && hits.iter().any(|&i| shape(i) != shape(first)) {
            let files: Vec<_> = hits.iter().map(|&i| self.file(self.defs[i].module)).collect();
            return Err(format!("`{name}` in {} has different definitions: {}", here.file, files.join(", ")));
        }
        Ok(Some(first))
    }

    /// A type as it is in the contract. `names` are generic parameters,
    /// `found` gets the definitions it needs.
    fn write(
        &self,
        ty: &Type,
        module: usize,
        names: &HashMap<String, String>,
        found: &mut Vec<usize>,
    ) -> Result<String, String> {
        let unreadable =
            |what: &str| Err(format!("{}: {what} cannot be put in the contract", self.file(module)));
        let path = match ty {
            Type::Reference(inner) => return self.write(&inner.elem, module, names, found),
            Type::Paren(inner) => return self.write(&inner.elem, module, names, found),
            Type::Group(inner) => return self.write(&inner.elem, module, names, found),
            Type::Slice(inner) => {
                return Ok(format!("Vec<{}>", self.write(&inner.elem, module, names, found)?))
            }
            Type::Tuple(tuple) => {
                let parts: Result<Vec<_>, _> =
                    tuple.elems.iter().map(|part| self.write(part, module, names, found)).collect();
                return Ok(format!("({})", parts?.join(", ")));
            }
            Type::Path(path) if path.qself.is_none() => &path.path,
            _ => return unreadable("a type that is neither a name, a list nor a tuple"),
        };
        let mut arguments = Vec::new();
        if let Some(syn::PathArguments::AngleBracketed(list)) = path.segments.last().map(|s| &s.arguments) {
            for argument in &list.args {
                match argument {
                    syn::GenericArgument::Lifetime(_) => {}
                    syn::GenericArgument::Type(ty) => arguments.push(self.write(ty, module, names, found)?),
                    _ => return unreadable("a type with a constant or an associated type"),
                }
            }
        }
        let name = last(path);
        if let Some(known) = names.get(&name).filter(|_| path.segments.len() == 1) {
            return Ok(known.clone());
        }
        let name = match self.resolve(module, segments(path))? {
            Some(def) => {
                let Def { name, module, item } = &self.defs[def];
                if let Definition::Alias(alias) = item {
                    let names =
                        alias.generics.type_params().map(|p| p.ident.to_string()).zip(arguments).collect();
                    return self.write(&alias.ty, *module, &names, found);
                }
                found.push(def);
                name.clone()
            }
            None => match name.as_str() {
                // The same JSON as what is in them.
                "Box" | "Arc" | "Rc" | "Cow" if arguments.len() == 1 => return Ok(arguments.remove(0)),
                "str" => "String".into(),
                "Path" => "PathBuf".into(),
                _ if PLAIN.contains(&name.as_str()) => name,
                _ => return unreadable(&format!("`{name}`, which is not defined in the workspace,")),
            },
        };
        Ok(if arguments.is_empty() { name } else { format!("{name}<{}>", arguments.join(", ")) })
    }

    /// Fields or variants, with the serde attributes that shape the JSON.
    fn describe(&self, def: usize, found: &mut Vec<usize>) -> Result<Value, String> {
        let Def { name, module, item } = &self.defs[def];
        let (attrs, generics) = match item {
            Definition::Struct(item) => (&item.attrs, &item.generics),
            Definition::Enum(item) => (&item.attrs, &item.generics),
            Definition::Alias(_) => return Ok(Value::Null),
        };
        let derived = attrs.iter().filter(|attr| attr.path().is_ident("derive")).any(|attr| {
            let list = attr
                .parse_args_with(Punctuated::<syn::Path, Token![,]>::parse_terminated)
                .unwrap_or_default();
            list.iter().any(|path| ["Serialize", "Deserialize"].contains(&last(path).as_str()))
        });
        if !derived || self.by_hand.contains(name) {
            return Err(format!(
                "{}: the JSON of `{name}` is not derived with serde, so the contract cannot show it",
                self.file(*module)
            ));
        }
        let names: HashMap<_, _> =
            generics.type_params().map(|p| (p.ident.to_string(), p.ident.to_string())).collect();
        let mut out = BTreeMap::new();
        match item {
            Definition::Struct(item) => self.fields(&item.fields, *module, &names, found, &mut out)?,
            Definition::Enum(item) => {
                let mut variants = BTreeMap::new();
                for variant in item.variants.iter().filter(|variant| active(&variant.attrs)) {
                    let mut one = BTreeMap::new();
                    self.fields(&variant.fields, *module, &names, found, &mut one)?;
                    self.serde(&variant.attrs, *module, found, &mut one)?;
                    variants.insert(variant.ident.unraw().to_string(), json!(one));
                }
                out.insert("variants", json!(variants));
            }
            Definition::Alias(_) => {}
        }
        self.serde(attrs, *module, found, &mut out)?;
        if out.get("serde").is_some_and(|serde| serde.to_string().contains("untagged")) {
            // Read by trying one variant after the other.
            if let Definition::Enum(item) = item {
                out.insert("order", item.variants.iter().map(|v| v.ident.to_string()).collect());
            }
        }
        Ok(json!(out))
    }

    fn fields(
        &self,
        fields: &Fields,
        module: usize,
        names: &HashMap<String, String>,
        found: &mut Vec<usize>,
        out: &mut BTreeMap<&str, Value>,
    ) -> Result<(), String> {
        let mut written = Vec::new();
        for field in fields.iter().filter(|field| active(&field.attrs)) {
            let mut one = BTreeMap::new();
            self.serde(&field.attrs, module, found, &mut one)?;
            let skipped = one.get("serde").is_some_and(|serde| {
                serde.as_array().is_some_and(|all| all.iter().any(|attribute| attribute == "skip"))
            });
            let ty = if skipped { None } else { Some(self.write(&field.ty, module, names, found)?) };
            written.push((
                field.ident.as_ref().map(|name| name.unraw().to_string()),
                match (ty, one.is_empty()) {
                    (Some(ty), true) => json!(ty),
                    (ty, _) => {
                        one.extend(ty.map(|ty| ("type", json!(ty))));
                        json!(one)
                    }
                },
            ));
        }
        match fields {
            Fields::Named(_) => {
                let named: BTreeMap<_, _> =
                    written.into_iter().map(|(name, ty)| (name.unwrap_or_default(), ty)).collect();
                out.insert("fields", json!(named));
            }
            Fields::Unnamed(_) => {
                out.insert("tuple", written.into_iter().map(|(_, ty)| ty).collect());
            }
            Fields::Unit => {}
        }
        Ok(())
    }

    fn serde(
        &self,
        attrs: &[Attribute],
        module: usize,
        found: &mut Vec<usize>,
        out: &mut BTreeMap<&str, Value>,
    ) -> Result<(), String> {
        let fail = |e: &dyn std::fmt::Display| {
            format!("{}: a serde attribute cannot be read: {e}", self.file(module))
        };
        let parse = Punctuated::<Meta, Token![,]>::parse_terminated;
        let mut all = Vec::new();
        for attr in attrs {
            if attr.path().is_ident("cfg_attr") {
                let parts = attr.parse_args_with(parse).map_err(|e| fail(&e))?;
                if parts.iter().any(|part| part.path().is_ident("serde")) {
                    return Err(fail(&"it is inside `cfg_attr`"));
                }
            }
            if attr.path().is_ident("serde") {
                all.extend(attr.parse_args_with(parse).map_err(|e| fail(&e))?);
            }
        }
        let mut texts = Vec::new();
        for meta in all {
            let key = last(meta.path());
            if ["crate", "bound", "borrow", "expecting"].contains(&key.as_str()) {
                continue; // nothing of it is in the JSON
            }
            let Meta::NameValue(pair) = &meta else {
                texts.push(meta_text(&meta).ok_or_else(|| fail(&key))?);
                continue;
            };
            let mut value = literal(&pair.value).ok_or_else(|| fail(&key))?;
            if ["from", "into", "try_from", "remote"].contains(&key.as_str()) {
                let ty = syn::parse_str(&value).map_err(|e| fail(&e))?;
                value = self.write(&ty, module, &HashMap::new(), found)?;
            } else if !["rename", "alias", "rename_all", "rename_all_fields", "tag", "content"]
                .contains(&key.as_str())
            {
                value = value.rsplit("::").next().unwrap_or_default().into(); // a function, wherever it is
            }
            texts.push(format!("{key} = {value:?}"));
        }
        texts.sort();
        if !texts.is_empty() {
            out.insert("serde", json!(texts));
        }
        Ok(())
    }
}

fn meta_text(meta: &Meta) -> Option<String> {
    Some(match meta {
        Meta::Path(path) => last(path),
        Meta::NameValue(pair) => format!("{} = {:?}", last(&pair.path), literal(&pair.value)?),
        Meta::List(list) => {
            let inner = list.parse_args_with(Punctuated::<Meta, Token![,]>::parse_terminated).ok()?;
            let inner: Option<Vec<_>> = inner.iter().map(meta_text).collect();
            format!("{}({})", last(&list.path), inner?.join(", "))
        }
    })
}

fn imports(tree: &syn::UseTree, before: &mut Vec<String>, module: &mut Module) {
    let with = |before: &[String], name: String| before.iter().cloned().chain([name]).collect::<Vec<_>>();
    match tree {
        syn::UseTree::Path(path) => {
            before.push(path.ident.unraw().to_string());
            imports(&path.tree, before, module);
            before.pop();
        }
        syn::UseTree::Group(group) => group.items.iter().for_each(|tree| imports(tree, before, module)),
        syn::UseTree::Glob(_) => module.globs.push(before.clone()),
        syn::UseTree::Name(name) if name.ident == "self" => {
            module.uses.extend(before.last().cloned().map(|name| (name, before.clone())));
        }
        syn::UseTree::Name(name) => {
            let name = name.ident.unraw().to_string();
            module.uses.insert(name.clone(), with(before, name));
        }
        syn::UseTree::Rename(rename) => {
            let full = if rename.ident == "self" {
                before.clone()
            } else {
                with(before, rename.ident.unraw().to_string())
            };
            module.uses.insert(rename.rename.unraw().to_string(), full);
        }
    }
}

// ---- commands ----

/// What `#[tauri::command]` says: whether `async`, and its `rename`s.
type Options = (bool, HashMap<String, String>);

fn command_attribute(function: &syn::ItemFn) -> Option<Result<Options, String>> {
    let attr = function.attrs.iter().find(|attr| {
        let path = segments(attr.path());
        path == ["tauri", "command"] || path == ["command"]
    })?;
    if matches!(attr.meta, Meta::Path(_)) {
        return Some(Ok((false, HashMap::new())));
    }
    let options = attr.parse_args_with(|input: ParseStream| {
        let (mut is_async, mut options) = (false, HashMap::new());
        while !input.is_empty() {
            if input.parse::<Option<Token![async]>>()?.is_some() {
                is_async = true;
            } else {
                let pair: syn::MetaNameValue = input.parse()?;
                let value = literal(&pair.value).ok_or_else(|| input.error("not a text"))?;
                options.insert(last(&pair.path), value);
            }
            input.parse::<Option<Token![,]>>()?;
        }
        Ok((is_async, options))
    });
    Some(options.map_err(|e| format!("#[tauri::command] of `{}`: {e}", function.sig.ident)))
}

fn camel_case(name: &str) -> String {
    let mut out = String::new();
    for part in name.split('_').filter(|part| !part.is_empty()) {
        let (first, rest) = part.split_at(1);
        out += &if out.is_empty() { first.to_lowercase() } else { first.to_uppercase() };
        out += rest;
    }
    out
}

fn command(
    code: &Code,
    module: usize,
    function: &syn::ItemFn,
    (is_async, options): Options,
    found: &mut Vec<usize>,
) -> Result<Value, String> {
    let mut args = BTreeMap::new();
    for argument in &function.sig.inputs {
        let syn::FnArg::Typed(argument) = argument else { return Err("a command with `self`".into()) };
        if let Type::Path(path) = &*argument.ty {
            if INJECTED.contains(&last(&path.path).as_str())
                && code.resolve(module, segments(&path.path))?.is_none()
            {
                continue;
            }
        }
        let Pat::Ident(name) = &*argument.pat else {
            return Err(format!("`{}` has an argument without a name", function.sig.ident));
        };
        let name = name.ident.unraw().to_string();
        let name = match options.get("rename_all").map(String::as_str) {
            Some("snake_case") => name,
            _ => camel_case(&name),
        };
        args.insert(name, json!(code.write(&argument.ty, module, &HashMap::new(), found)?));
    }
    let returns = match &function.sig.output {
        syn::ReturnType::Default => "()".into(),
        syn::ReturnType::Type(_, ty) => code.write(ty, module, &HashMap::new(), found)?,
    };
    let kind = if is_async || function.sig.asyncness.is_some() { "async" } else { "sync" };
    Ok(json!({ "args": args, "kind": kind, "returns": returns }))
}

// ---- events ----

type Known = Option<(Type, usize)>;

/// What `json!` is given.
enum Json {
    Object(Vec<(String, Json)>),
    List(Vec<Json>),
    Value(Box<Expr>),
}

fn parse_json(input: ParseStream) -> syn::Result<Json> {
    let inner;
    if input.peek(syn::token::Brace) {
        syn::braced!(inner in input);
        let mut keys = Vec::new();
        while !inner.is_empty() {
            let key: syn::LitStr = inner.parse()?;
            inner.parse::<Token![:]>()?;
            keys.push((key.value(), parse_json(&inner)?));
            inner.parse::<Option<Token![,]>>()?;
        }
        return Ok(Json::Object(keys));
    }
    if input.peek(syn::token::Bracket) {
        syn::bracketed!(inner in input);
        let list =
            inner.call(|input| Punctuated::<Json, Token![,]>::parse_terminated_with(input, parse_json))?;
        return Ok(Json::List(list.into_iter().collect()));
    }
    Ok(Json::Value(input.parse()?))
}

/// Walks through all code, knowing the types of variables as far as they are
/// written down, and notes what is sent.
struct Events<'a> {
    code: &'a Code,
    enums: &'a [EventEnum],
    /// Per enum: variant -> name and payload.
    variants: Vec<BTreeMap<String, (String, Value)>>,
    module: usize,
    self_type: Option<Type>,
    scopes: Vec<HashMap<String, Known>>,
    /// Types of the parameters of the closure that comes next.
    closure: Vec<Type>,
    events: BTreeMap<String, Value>,
    found: Vec<usize>,
    /// An event enum is handed to the window.
    passed_on: bool,
    /// Texts that look like the name of an event.
    mentioned: Vec<(String, usize)>,
    handlers: Vec<Vec<String>>,
    problems: Vec<String>,
}

impl Events<'_> {
    fn problem(&mut self, text: impl std::fmt::Display) {
        self.problems.push(format!("{}: {text}", self.code.file(self.module)));
    }

    fn bind(&mut self, pat: &Pat, known: Known) {
        match pat {
            Pat::Ident(name) => {
                let name = name.ident.unraw().to_string();
                self.scopes.last_mut().expect("a scope").insert(name, known);
            }
            Pat::Type(typed) => self.bind(&typed.pat, Some(((*typed.ty).clone(), self.module))),
            Pat::Reference(inner) => self.bind(&inner.pat, known),
            Pat::Paren(inner) => self.bind(&inner.pat, known),
            Pat::Guard(inner) => self.bind(&inner.pat, known),
            Pat::Or(any) => any.cases.iter().for_each(|case| self.bind(case, known.clone())),
            Pat::Tuple(all) => all.elems.iter().for_each(|part| self.bind(part, None)),
            Pat::Slice(all) => all.elems.iter().for_each(|part| self.bind(part, None)),
            Pat::Struct(all) => {
                let fields = self.fields_of(&all.path);
                for field in &all.fields {
                    let syn::Member::Named(name) = &field.member else { continue };
                    let ty = fields.as_ref().and_then(|(fields, module)| {
                        let field = fields.iter().find(|field| field.ident.as_ref() == Some(name))?;
                        Some((field.ty.clone(), *module))
                    });
                    self.bind(&field.pat, ty);
                }
            }
            Pat::TupleStruct(all) => {
                let fields = self.fields_of(&all.path);
                for (at, part) in all.elems.iter().enumerate() {
                    let ty = fields
                        .as_ref()
                        .and_then(|(fields, module)| Some((fields.iter().nth(at)?.ty.clone(), *module)));
                    self.bind(part, ty);
                }
            }
            _ => {}
        }
    }

    /// Of a struct, or of a variant of an enum.
    fn fields_of(&self, path: &syn::Path) -> Option<(Fields, usize)> {
        if let Some((def, variant)) = self.variant(path) {
            let Def { item: Definition::Enum(item), module, .. } = &self.code.defs[def] else { return None };
            let variant = item.variants.iter().find(|v| v.ident == variant)?;
            return Some((variant.fields.clone(), *module));
        }
        match &self.code.defs[self.def(path, self.module)?] {
            Def { item: Definition::Struct(item), module, .. } => Some((item.fields.clone(), *module)),
            _ => None,
        }
    }

    fn def(&self, path: &syn::Path, module: usize) -> Option<usize> {
        match &self.self_type {
            Some(Type::Path(own)) if path.is_ident("Self") => {
                self.code.resolve(module, segments(&own.path)).ok()?
            }
            _ => self.code.resolve(module, segments(path)).ok()?,
        }
    }

    /// `Event::Prompt` -> the enum and "Prompt".
    fn variant(&self, path: &syn::Path) -> Option<(usize, String)> {
        let mut path = path.clone();
        let variant = path.segments.pop()?.ident.to_string();
        path.segments.pop_punct();
        if path.segments.is_empty() {
            return None;
        }
        let def = self.def(&path, self.module)?;
        matches!(&self.code.defs[def].item, Definition::Enum(item) if item.variants.iter().any(|v| v.ident == variant))
            .then_some((def, variant))
    }

    /// The type of an expression, where the source shows it.
    fn infer(&self, expr: &Expr) -> Known {
        let named = |name: &str| Some((syn::parse_str(name).expect("a type"), self.module));
        match expr {
            Expr::Reference(inner) => self.infer(&inner.expr),
            Expr::Paren(inner) => self.infer(&inner.expr),
            Expr::Group(inner) => self.infer(&inner.expr),
            Expr::Unary(syn::ExprUnary { op: syn::UnOp::Deref(_), expr, .. }) => self.infer(expr),
            Expr::Cast(cast) => Some(((*cast.ty).clone(), self.module)),
            Expr::Path(path) => {
                let name = path.path.get_ident()?.unraw().to_string();
                self.scopes.iter().rev().find_map(|scope| scope.get(&name)).cloned().flatten()
            }
            Expr::Lit(literal) => match &literal.lit {
                Lit::Str(_) => named("String"),
                Lit::Bool(_) => named("bool"),
                Lit::Int(number) => named(if number.suffix().is_empty() { "i32" } else { number.suffix() }),
                Lit::Float(_) => named("f64"),
                _ => None,
            },
            Expr::Struct(item) => Some((
                Type::Path(syn::TypePath { attrs: vec![], qself: None, path: item.path.clone() }),
                self.module,
            )),
            Expr::Field(field) => {
                let (ty, module) = self.infer(&field.base)?;
                let mut ty = &ty;
                while let Type::Reference(inner) = ty {
                    ty = &inner.elem;
                }
                let Type::Path(path) = ty else { return None };
                let Def { item: Definition::Struct(item), module, .. } =
                    &self.code.defs[self.def(&path.path, module)?]
                else {
                    return None;
                };
                let found = item.fields.iter().enumerate().find(|(at, known)| match &field.member {
                    syn::Member::Named(name) => known.ident.as_ref() == Some(name),
                    syn::Member::Unnamed(index) => index.index as usize == *at,
                })?;
                Some((found.1.ty.clone(), *module))
            }
            Expr::MethodCall(call) => match call.method.to_string().as_str() {
                "clone" | "cloned" | "to_owned" | "as_ref" | "as_deref" | "as_str" => {
                    self.infer(&call.receiver)
                }
                "to_string" | "encode" => named("String"),
                _ => None,
            },
            Expr::Macro(call) if call.mac.path.is_ident("format") => named("String"),
            _ => None,
        }
    }

    fn write(&mut self, (ty, module): (Type, usize)) -> Result<String, String> {
        self.code.write(&ty, module, &HashMap::new(), &mut self.found)
    }

    fn payload(&mut self, event: &str, expr: &Expr) -> Result<Value, String> {
        match expr {
            Expr::Reference(inner) => return self.payload(event, &inner.expr),
            Expr::Paren(inner) => return self.payload(event, &inner.expr),
            Expr::Block(block) => {
                if let [syn::Stmt::Expr(tail, None)] = &block.block.stmts[..] {
                    return self.payload(event, tail);
                }
            }
            Expr::Macro(call) if last(&call.mac.path) == "json" => {
                let json = call.mac.parse_body_with(parse_json).map_err(|e| format!("event {event}: {e}"))?;
                return self.json(event, "", json);
            }
            Expr::Call(call) => {
                if matches!(&*call.func, Expr::Path(path) if last(&path.path) == "to_value")
                    && call.args.len() == 1
                {
                    return self.payload(event, &call.args[0]);
                }
            }
            Expr::MethodCall(call) => {
                let method = call.method.to_string();
                if ["unwrap", "expect", "unwrap_or_default", "unwrap_or", "unwrap_or_else"]
                    .contains(&method.as_str())
                {
                    return self.payload(event, &call.receiver);
                }
            }
            _ => {}
        }
        let (ty, module) = self.infer(expr).ok_or_else(|| {
            format!("event {event}: the type of what is sent cannot be read; name it in the code")
        })?;
        // A plain struct is the same JSON as its keys written one by one.
        let mut bare = &ty;
        while let Type::Reference(inner) = bare {
            bare = &inner.elem;
        }
        if let Type::Path(path) = bare {
            if let Some(def) = self.def(&path.path, module) {
                let mut found = Vec::new();
                let shape = self.code.describe(def, &mut found)?;
                let fields = shape.get("fields").filter(|_| shape.as_object().is_some_and(|o| o.len() == 1));
                let plain = |fields: &&Value| {
                    fields.as_object().is_some_and(|all| all.values().all(Value::is_string))
                };
                if let Some(fields) = fields.filter(plain) {
                    self.found.extend(found);
                    return Ok(fields.clone());
                }
            }
        }
        Ok(json!(self.write((ty, module))?))
    }

    fn json(&mut self, event: &str, key: &str, json: Json) -> Result<Value, String> {
        Ok(match json {
            Json::Object(keys) => {
                let mut out = BTreeMap::new();
                for (key, value) in keys {
                    let value = self.json(event, &key, value)?;
                    out.insert(key, value);
                }
                json!(out)
            }
            Json::List(list) => list
                .into_iter()
                .map(|value| self.json(event, key, value))
                .collect::<Result<Vec<_>, _>>()?
                .into(),
            Json::Value(expr) if key.is_empty() => self.payload(event, &expr)?,
            Json::Value(expr) => {
                if let Some(known) = self.infer(&expr) {
                    return Ok(json!(self.write(known)?));
                }
                let variable = match &*expr {
                    Expr::Path(path) => path.path.get_ident().map(ToString::to_string).unwrap_or_default(),
                    _ => String::new(),
                };
                if variable == "null" {
                    return Ok(json!("null"));
                }
                let known =
                    READ_BY_HAND.iter().find(|entry| (entry.0, entry.1, entry.2) == (event, key, &*variable));
                json!(known.map(|entry| entry.3).ok_or_else(|| format!(
                    "event {event}: the type of `{key}` cannot be read; name it in the code or in READ_BY_HAND"
                ))?)
            }
        })
    }

    fn note(&mut self, name: String, payload: Value) {
        match self.events.get(&name) {
            Some(known) if *known != payload => {
                self.problem(format!("event {name} is sent with {payload}, and elsewhere with {known}"));
            }
            _ => drop(self.events.insert(name, payload)),
        }
    }

    fn text(&self, expr: &Expr) -> Option<String> {
        if let Expr::Path(path) = expr {
            let name = last(&path.path);
            let mut values = self.code.texts.iter().filter(|(known, ..)| *known == name);
            let here = values.clone().find(|(_, module, _)| *module == self.module);
            return here.or_else(|| values.next()).map(|(.., text)| text.clone());
        }
        literal(expr)
    }

    fn sent(&mut self, name: &Expr, payload: &Expr) {
        let calls = |expr: &Expr, method: &str| matches!(expr, Expr::MethodCall(call) if call.method == method && call.args.is_empty());
        if calls(name, "name") && calls(payload, "payload") && !self.enums.is_empty() {
            self.passed_on = true;
            return;
        }
        let Some(name) = self.text(name) else {
            return self.problem("an event is sent whose name cannot be read");
        };
        match self.payload(&name, payload) {
            Ok(payload) => self.note(name, payload),
            Err(e) => self.problem(e),
        }
    }

    /// Variant -> name and payload, from the two functions of the enum.
    fn read_enum(&mut self, item: &EventEnum) -> BTreeMap<String, (String, Value)> {
        struct Arms(Vec<syn::Arm>);
        impl Visit<'_> for Arms {
            fn visit_expr_match(&mut self, node: &syn::ExprMatch) {
                self.0.extend(node.arms.iter().cloned());
            }
        }
        let arms = |function: &syn::ImplItemFn| {
            let mut arms = Arms(Vec::new());
            arms.visit_block(&function.block);
            let split = |arm: syn::Arm| match arm.pat {
                Pat::Or(any) => any.cases.iter().map(|case| (case.clone(), arm.body.clone())).collect(),
                pat => vec![(pat, arm.body)],
            };
            arms.0.into_iter().flat_map(split).collect::<Vec<_>>()
        };
        let Def { name: enum_name, item: Definition::Enum(definition), .. } = &self.code.defs[item.def]
        else {
            return BTreeMap::new();
        };
        self.module = item.module;
        self.self_type = syn::parse_str(enum_name).ok();
        let variant = |this: &Self, pat: &Pat| match pat {
            Pat::Struct(pat) => this.variant(&pat.path).map(|v| v.1),
            Pat::TupleStruct(pat) => this.variant(&pat.path).map(|v| v.1),
            Pat::Path(pat) => this.variant(&pat.path).map(|v| v.1),
            _ => None,
        };
        let mut names = HashMap::new();
        for (pat, body) in arms(&item.name) {
            match (variant(self, &pat), self.text(&body)) {
                (Some(variant), Some(name)) => drop(names.insert(variant, name)),
                _ => self.problem(format!("name() of `{enum_name}` has an arm that cannot be read")),
            }
        }
        let mut out = BTreeMap::new();
        for (pat, body) in arms(&item.payload) {
            let Some((variant, name)) =
                variant(self, &pat).and_then(|v| Some((v.clone(), names.get(&v)?.clone())))
            else {
                self.problem(format!("payload() of `{enum_name}` has an arm that cannot be read"));
                continue;
            };
            self.scopes.push(HashMap::new());
            self.bind(&pat, None);
            match self.payload(&name, &body) {
                Ok(payload) => drop(out.insert(variant, (name, payload))),
                Err(e) => self.problem(e),
            }
            self.scopes.pop();
        }
        for variant in definition.variants.iter().filter(|v| !out.contains_key(&v.ident.to_string())) {
            self.problem(format!("the name and payload of `{enum_name}::{}` cannot be read", variant.ident));
        }
        self.self_type = None;
        out
    }

    fn variant_sent(&mut self, path: &syn::Path) {
        let Some((def, variant)) = self.variant(path) else { return };
        let Some(at) = self.enums.iter().position(|e| e.def == def) else { return };
        if let Some((name, payload)) = self.variants[at].get(&variant).cloned() {
            self.note(name, payload);
        }
    }

    fn function(&mut self, signature: &syn::Signature, block: &syn::Block) {
        self.scopes.push(HashMap::new());
        self.bind_self();
        for argument in &signature.inputs {
            if let syn::FnArg::Typed(argument) = argument {
                self.bind(&argument.pat, Some(((*argument.ty).clone(), self.module)));
            }
        }
        self.visit_block(block);
        self.scopes.pop();
    }

    fn bind_self(&mut self) {
        let own = self.self_type.clone().map(|ty| (ty, self.module));
        self.scopes.last_mut().expect("a scope").insert("self".into(), own);
    }

    /// Visits arguments. A closure gets the types of its parameters from the
    /// function it is given to, if that is in the same file.
    fn arguments(&mut self, name: &str, args: &Punctuated<Expr, Token![,]>) {
        let mut same =
            self.code.functions.iter().filter(|(module, sig)| *module == self.module && sig.ident == name);
        let signature = same.next().filter(|_| same.next().is_none()).map(|(_, sig)| sig);
        for (at, argument) in args.iter().enumerate() {
            if matches!(argument, Expr::Closure(_)) {
                let typed = |arg: &syn::FnArg| {
                    if let syn::FnArg::Typed(arg) = arg {
                        Some((*arg.ty).clone())
                    } else {
                        None
                    }
                };
                let ty = signature.and_then(|sig| sig.inputs.iter().filter_map(typed).nth(at));
                if let Some(Type::ImplTrait(ty)) = ty {
                    for bound in &ty.bounds {
                        let syn::TypeParamBound::Trait(bound) = bound else { continue };
                        if let Some(syn::PathArguments::Parenthesized(inner)) =
                            bound.path.segments.last().map(|s| &s.arguments)
                        {
                            self.closure = inner.inputs.iter().map(|input| input.ty.clone()).collect();
                        }
                    }
                }
            }
            self.visit_expr(argument);
            self.closure.clear();
        }
    }
}

impl<'ast> Visit<'ast> for Events<'_> {
    fn visit_item_fn(&mut self, node: &'ast syn::ItemFn) {
        self.function(&node.sig, &node.block);
    }

    fn visit_impl_item_fn(&mut self, node: &'ast syn::ImplItemFn) {
        self.function(&node.sig, &node.block);
    }

    fn visit_item_impl(&mut self, node: &'ast syn::ItemImpl) {
        let before = self.self_type.replace((*node.self_ty).clone());
        visit::visit_item_impl(self, node);
        self.self_type = before;
    }

    fn visit_block(&mut self, node: &'ast syn::Block) {
        self.scopes.push(HashMap::new());
        visit::visit_block(self, node);
        self.scopes.pop();
    }

    fn visit_local(&mut self, node: &'ast syn::Local) {
        let mut known = None;
        if let Some(init) = &node.init {
            self.visit_expr(&init.expr);
            if let Some((_, other)) = &init.diverge {
                self.visit_expr(other);
            }
            known = self.infer(&init.expr);
        }
        self.bind(&node.pat, known);
    }

    fn visit_expr_let(&mut self, node: &'ast syn::ExprLet) {
        self.visit_expr(&node.expr);
        self.bind(&node.pat, None);
    }

    fn visit_expr_for_loop(&mut self, node: &'ast syn::ExprForLoop) {
        self.visit_expr(&node.expr);
        self.scopes.push(HashMap::new());
        self.bind(&node.pat, None);
        self.visit_block(&node.body);
        self.scopes.pop();
    }

    fn visit_arm(&mut self, node: &'ast syn::Arm) {
        self.scopes.push(HashMap::new());
        self.bind(&node.pat, None);
        visit::visit_arm(self, node);
        self.scopes.pop();
    }

    fn visit_expr_closure(&mut self, node: &'ast syn::ExprClosure) {
        let mut types = std::mem::take(&mut self.closure).into_iter();
        self.scopes.push(HashMap::new());
        for input in &node.inputs {
            let known = types.next().map(|ty| (ty, self.module));
            self.bind(input, known);
        }
        self.visit_expr(&node.body);
        self.scopes.pop();
    }

    fn visit_expr_method_call(&mut self, node: &'ast syn::ExprMethodCall) {
        let method = node.method.to_string();
        if let Some((_, at)) = SENDERS.iter().find(|(name, at)| *name == method && node.args.len() >= at + 2)
        {
            self.sent(&node.args[*at], &node.args[at + 1]);
        }
        self.visit_expr(&node.receiver);
        self.arguments(&method, &node.args);
    }

    fn visit_expr_call(&mut self, node: &'ast syn::ExprCall) {
        self.visit_expr(&node.func);
        let Expr::Path(path) = &*node.func else { return self.arguments("", &node.args) };
        let name = last(&path.path);
        // `Emitter::emit(app, name, payload)`
        let sender = SENDERS.iter().find(|(known, at)| *known == name && node.args.len() >= at + 3);
        if let Some((_, at)) = sender.filter(|_| path.path.segments.len() > 1) {
            self.sent(&node.args[at + 1], &node.args[at + 2]);
        }
        self.arguments(&name, &node.args);
    }

    fn visit_expr_path(&mut self, node: &'ast syn::ExprPath) {
        self.variant_sent(&node.path);
    }

    fn visit_expr_struct(&mut self, node: &'ast syn::ExprStruct) {
        self.variant_sent(&node.path);
        visit::visit_expr_struct(self, node);
    }

    fn visit_lit_str(&mut self, node: &'ast syn::LitStr) {
        let text = node.value();
        let name = text.strip_prefix("gud://").or_else(|| text.strip_prefix("cli://"));
        if name
            .is_some_and(|name| !name.is_empty() && name.chars().all(|c| c.is_ascii_lowercase() || c == '-'))
        {
            self.mentioned.push((text, self.module));
        }
    }

    fn visit_macro(&mut self, node: &'ast syn::Macro) {
        let name = last(&node.path);
        if name == "generate_handler" {
            let parse = |input: ParseStream| {
                let attrs = input.call(Attribute::parse_outer)?;
                Ok((active(&attrs), input.parse::<syn::Path>()?))
            };
            let list = (|input: ParseStream| Punctuated::<_, Token![,]>::parse_terminated_with(input, parse))
                .parse2(node.tokens.clone());
            match list {
                Ok(list) => {
                    self.handlers.push(list.iter().filter(|item| item.0).map(|item| last(&item.1)).collect())
                }
                Err(e) => self.problem(format!("generate_handler! cannot be read: {e}")),
            }
        } else if name == "matches" {
            // Looks at a value, sends nothing.
        } else if let Ok(list) = node.parse_body_with(Punctuated::<Expr, Token![,]>::parse_terminated) {
            list.iter().for_each(|expr| self.visit_expr(expr));
        } else if let Ok(list) = node.parse_body_with(syn::Block::parse_within) {
            list.iter().for_each(|statement| self.visit_stmt(statement));
        } else {
            let text = node.tokens.to_string().replace(' ', "");
            let enums = self.enums.iter().map(|e| format!("{}::", self.code.defs[e.def].name));
            let mut hints = SENDERS.iter().map(|(name, _)| format!(".{name}(")).chain(enums);
            if hints.any(|hint| text.contains(&hint)) {
                self.problem(format!(
                    "{name}! seems to send an event; move that into a function to make it readable"
                ));
            }
        }
    }
}

// ---- the contract ----

struct Contract {
    json: Value,
    functions: Vec<String>,
    registered: Vec<String>,
    problems: Vec<String>,
}

fn contract(files: &[(String, String)]) -> Contract {
    let code = Code::read(files);
    let (mut problems, mut found) = (Vec::new(), Vec::new());

    let (mut functions, mut commands) = (Vec::new(), BTreeMap::new());
    for (module, item) in &code.items {
        let Item::Fn(function) = item else { continue };
        let Some(options) = command_attribute(function) else { continue };
        functions.push(function.sig.ident.unraw().to_string());
        let written = options.and_then(|options| {
            let name =
                options.1.get("rename").cloned().unwrap_or_else(|| function.sig.ident.unraw().to_string());
            Ok((name, command(&code, *module, function, options, &mut found)?))
        });
        match written {
            Ok((name, command)) => {
                if commands.insert(name.clone(), command).is_some() {
                    problems.push(format!("two commands are called {name}"));
                }
            }
            Err(e) => problems.push(e),
        }
    }

    let mut enums = Vec::new();
    for (module, item) in &code.items {
        let Item::Impl(item) = item else { continue };
        let method = |name: &str| {
            item.items.iter().find_map(|item| match item {
                syn::ImplItem::Fn(f) if f.sig.ident == name => Some(f.clone()),
                _ => None,
            })
        };
        let (None, Type::Path(ty), Some(name), Some(payload)) =
            (&item.trait_, &*item.self_ty, method("name"), method("payload"))
        else {
            continue;
        };
        if let Ok(Some(def)) = code.resolve(*module, segments(&ty.path)) {
            if matches!(code.defs[def].item, Definition::Enum(_)) {
                enums.push(EventEnum { def, name, payload, module: *module });
            }
        }
    }
    let mut walk = Events {
        code: &code,
        enums: &enums,
        variants: Vec::new(),
        module: 0,
        self_type: None,
        scopes: vec![HashMap::new()],
        closure: Vec::new(),
        events: BTreeMap::new(),
        found,
        passed_on: false,
        mentioned: Vec::new(),
        handlers: Vec::new(),
        problems,
    };
    for item in &enums {
        let variants = walk.read_enum(item);
        walk.variants.push(variants);
    }
    for (module, item) in &code.items {
        walk.module = *module;
        walk.visit_item(item);
    }
    if !enums.is_empty() && !walk.passed_on {
        walk.problems.push("no `emit(event.name(), event.payload())` hands the events to the window".into());
    }
    if walk.handlers.len() != 1 {
        walk.problems.push(format!("{} generate_handler! instead of one", walk.handlers.len()));
    }
    let Events { events, mut found, mentioned, handlers, mut problems, .. } = walk;
    for (name, module) in mentioned {
        if !events.contains_key(&name) {
            problems
                .push(format!("{}: event {name} has a name here, but nothing sends it", code.file(module)));
        }
    }

    let mut types: BTreeMap<String, (usize, Value)> = BTreeMap::new();
    let mut seen = HashSet::new();
    while let Some(def) = found.pop() {
        if !seen.insert(def) {
            continue;
        }
        let name = &code.defs[def].name;
        match code.describe(def, &mut found) {
            Err(e) => problems.push(e),
            Ok(shape) => match types.get(name) {
                Some((other, known)) if *known != shape => problems.push(format!(
                    "two different types called `{name}` reach the interface: {} and {}",
                    code.file(code.defs[*other].module),
                    code.file(code.defs[def].module)
                )),
                _ => drop(types.insert(name.clone(), (def, shape))),
            },
        }
    }
    let types: BTreeMap<_, _> = types.into_iter().map(|(name, (_, shape))| (name, shape)).collect();
    problems.sort();
    problems.dedup();
    let registered = handlers.into_iter().flatten().collect();
    Contract {
        json: json!({ "commands": commands, "events": events, "types": types }),
        functions,
        registered,
        problems,
    }
}

/// Every difference by name, such as
/// `commands.commit.args.path: gone, was "String"`.
fn differences(at: &str, before: &Value, after: &Value, out: &mut Vec<String>) {
    let (Value::Object(old), Value::Object(new)) = (before, after) else {
        if before != after {
            out.push(format!("{at}: was {before}, is now {after}"));
        }
        return;
    };
    let keys: std::collections::BTreeSet<_> = old.keys().chain(new.keys()).collect();
    for key in keys {
        let at = if at.is_empty() { key.clone() } else { format!("{at}.{key}") };
        match (old.get(key), new.get(key)) {
            (Some(old), Some(new)) => differences(&at, old, new, out),
            (Some(old), None) => out.push(format!("{at}: gone, was {old}")),
            (None, new) => out.push(format!("{at}: new, {}", new.unwrap_or(&Value::Null))),
        }
    }
}

// ---- the workspace ----

fn root() -> PathBuf {
    // Asked while running, so that a built test can look at a copy too.
    Path::new(&std::env::var("CARGO_MANIFEST_DIR").expect("run by cargo")).join("../..")
}

fn workspace() -> Contract {
    fn collect(folder: &Path, name: &str, out: &mut Vec<(String, String)>) {
        let entries = std::fs::read_dir(folder).unwrap_or_else(|e| panic!("{}: {e}", folder.display()));
        for entry in entries.map(|entry| entry.unwrap()) {
            let name = format!("{name}/{}", entry.file_name().to_string_lossy());
            if entry.path().is_dir() {
                collect(&entry.path(), &name, out);
            } else if name.ends_with(".rs") {
                out.push((name, std::fs::read_to_string(entry.path()).unwrap()));
            }
        }
    }
    let mut files = Vec::new();
    collect(&root().join("app/src-tauri/src"), "app/src-tauri/src", &mut files);
    for krate in std::fs::read_dir(root().join("crates")).unwrap().map(|entry| entry.unwrap()) {
        let source = krate.path().join("src");
        if source.is_dir() {
            collect(&source, &format!("crates/{}/src", krate.file_name().to_string_lossy()), &mut files);
        }
    }
    files.sort();
    contract(&files)
}

#[test]
fn the_contract_is_unchanged() {
    let now = workspace();
    assert!(now.problems.is_empty(), "the contract cannot be read:\n  {}", now.problems.join("\n  "));
    let file = root().join("app/contract.json");
    if std::env::var_os("UPDATE_CONTRACT").is_some_and(|value| value == "1") {
        std::fs::write(&file, serde_json::to_string_pretty(&now.json).unwrap() + "\n").unwrap();
    }
    let text = std::fs::read_to_string(&file).expect("app/contract.json");
    let mut changes = Vec::new();
    differences("", &serde_json::from_str(&text).unwrap(), &now.json, &mut changes);
    assert!(
        changes.is_empty(),
        "what the interface and the backend say to each other has changed:\n  {}\n\
         If that is meant, change app/ui too and run this test with UPDATE_CONTRACT=1.",
        changes.join("\n  ")
    );
}

#[test]
fn every_command_function_is_registered() {
    let now = workspace();
    let missing: Vec<_> = now.functions.iter().filter(|name| !now.registered.contains(name)).collect();
    assert!(missing.is_empty(), "not in generate_handler!: {missing:?}");
}

#[test]
fn every_registered_command_exists() {
    let now = workspace();
    let unknown: Vec<_> = now.registered.iter().filter(|name| !now.functions.contains(name)).collect();
    assert!(unknown.is_empty(), "in generate_handler!, but no #[tauri::command]: {unknown:?}");
    assert_eq!(now.registered.len(), 199);
    assert_eq!(now.json["commands"].as_object().unwrap().len(), 199);
}

// ---- the reader itself, on a small program ----

const SHELL: &str = r#"
    use tauri::{AppHandle, State};
    use gud_git::ops;
    const PROMPT: &str = "gud://prompt";
    struct Inner;
    #[derive(Serialize)]
    struct PromptInfo { id: String, target: Option<String> }
    #[tauri::command]
    async fn branches(state: State<'_, Inner>, path: String, max_count: Option<u32>) -> Result<Vec<ops::Branch>, String> {}
    #[tauri::command(async)]
    fn slow() {}
    #[tauri::command]
    fn write(state: State<'_, Inner>, app: AppHandle, id: String) -> Result<(), String> {
        let _ = app.emit("gud://output", json!({ "id": id, "line": format!("{id}") }));
        ask(|info| { let _ = app.emit(PROMPT, info); });
    }
    fn ask(show: impl Fn(&PromptInfo)) {}
    fn main() { tauri::generate_handler![branches, slow, write]; }
"#;
const GIT: &str = r#"
    #[derive(Debug, Serialize)]
    #[serde(rename_all = "camelCase")]
    pub struct Branch { pub name: String, #[serde(default)] pub kind: Kind, pub up: Option<String> }
    #[derive(Serialize)]
    pub enum Kind { Local, Remote { host: String } }
"#;

fn small(files: &[(&str, &str)]) -> Contract {
    contract(&files.iter().map(|(name, text)| (name.to_string(), text.to_string())).collect::<Vec<_>>())
}

/// What a change to the small program is reported as.
fn after(files: &[(&str, &str)]) -> String {
    let before = small(&[("app/src-tauri/src/main.rs", SHELL), ("crates/gud-git/src/ops/mod.rs", GIT)]);
    assert_eq!(before.problems, [""; 0]);
    let after = small(files);
    let mut out = after.problems;
    differences("", &before.json, &after.json, &mut out);
    out.join("\n")
}

#[test]
fn every_kind_of_change_is_reported_by_name() {
    for (from, to, report) in [
        ("max_count:", "limit:", "commands.branches.args.maxCount: gone, was \"Option<u32>\""),
        (
            "max_count: Option<u32>",
            "max_count: u32",
            "commands.branches.args.maxCount: was \"Option<u32>\", is now \"u32\"",
        ),
        ("async fn branches", "fn branches", "commands.branches.kind: was \"async\", is now \"sync\""),
        ("command(async)", "command", "commands.slow.kind: was \"async\", is now \"sync\""),
        ("#[tauri::command]\n    fn write", "fn write", "commands.write: gone"),
        ("Result<Vec<ops::Branch>, String>", "Vec<ops::Branch>", "commands.branches.returns: was"),
        ("\"line\":", "\"text\":", "events.gud://output.line: gone, was \"String\""),
        ("format!(\"{id}\")", "id.len() as u32", "events.gud://output.line: was \"String\", is now \"u32\""),
        ("format!(\"{id}\")", "unknown()", "event gud://output: the type of `line` cannot be read"),
        ("\"gud://prompt\"", "\"gud://ask\"", "events.gud://prompt: gone"),
        (
            "target: Option<String>",
            "target: String",
            "events.gud://prompt.target: was \"Option<String>\", is now \"String\"",
        ),
        ("pub name:", "pub title:", "types.Branch.fields.name: gone, was \"String\""),
        ("pub up:", "#[serde(rename = \"upstream\")] pub up:", "types.Branch.fields.up: was"),
        ("pub up:", "#[serde(flatten)] pub up:", "types.Branch.fields.up: was"),
        ("pub up:", "#[serde(skip)] pub up:", "types.Branch.fields.up: was"),
        ("#[serde(default)] ", "", "types.Branch.fields.kind: was"),
        ("camelCase", "kebab-case", "types.Branch.serde: was"),
        (
            "pub enum Kind",
            "#[serde(tag = \"t\")] pub enum Kind",
            "types.Kind.serde: new, [\"tag = \\\"t\\\"\"]",
        ),
        ("host: String", "host: Option<String>", "types.Kind.variants.Remote.fields.host: was"),
        ("Local,", "Here,", "types.Kind.variants.Local: gone"),
    ] {
        assert!(SHELL.contains(from) || GIT.contains(from), "{from} is not in the small program");
        let (shell, git) = (SHELL.replace(from, to), GIT.replace(from, to));
        let out = after(&[("app/src-tauri/src/main.rs", &shell), ("crates/gud-git/src/ops/mod.rs", &git)]);
        assert!(out.contains(report), "{from} -> {to} is reported as:\n{out}");
    }
}

#[test]
fn moving_code_is_no_change() {
    let shell = SHELL
        .replace("use gud_git::ops;", "mod lists; use gud_app::branches::Branch as Found;")
        .replace("ops::Branch", "Found");
    let (command, rest) = shell.split_at(shell.find("#[tauri::command(async)]").unwrap());
    let (top, command) = command.split_at(command.find("#[tauri::command]").unwrap());
    let main = format!("{top}{rest}").replace("[branches,", "[lists::branches,");
    let lists =
        format!("use tauri::State; use crate::Inner; use gud_app::branches::Branch as Found; {command}");
    let files = [
        ("app/src-tauri/src/main.rs", &*main),
        ("app/src-tauri/src/lists.rs", &lists),
        ("crates/gud-app/src/branches.rs", GIT),
    ];
    assert_eq!(after(&files), "");
}

const EVENTS: &str = r#"
    #[derive(Serialize)]
    pub struct PromptInfo { pub id: String, pub target: Option<String> }
    pub enum Event { Prompt(PromptInfo), Output { id: String, line: Vec<u8> } }
    impl Event {
        pub fn name(&self) -> &'static str {
            match self { Self::Prompt(_) => "gud://prompt", Event::Output { .. } => "gud://output" }
        }
        pub fn payload(&self) -> Value {
            match self {
                Event::Prompt(info) => serde_json::to_value(info).unwrap_or_default(),
                Event::Output { id, line } => json!({ "id": id, "line": STANDARD.encode(line) }),
            }
        }
    }
"#;

#[test]
fn events_from_an_enum_are_the_same_events() {
    let start = SHELL.find("let _ = app.emit(\"gud").unwrap();
    let end = SHELL.find("fn ask").unwrap();
    let shell = format!(
        "{}state.events.send(Event::Output {{ id, line }}); state.events.send(Event::Prompt(info)); }}
         fn send(app: &AppHandle, event: Event) {{ let _ = app.emit(event.name(), event.payload()); }} {}",
        &SHELL[..start],
        SHELL[end..].replace("fn ask(show: impl Fn(&PromptInfo)) {}", "")
    )
    .replace("const PROMPT: &str = \"gud://prompt\";", "use gud_app::events::{Event, PromptInfo};")
    .replace("#[derive(Serialize)]\n    struct PromptInfo { id: String, target: Option<String> }", "");
    let with = |shell: &str, events: &str| {
        after(&[
            ("app/src-tauri/src/main.rs", shell),
            ("crates/gud-git/src/ops/mod.rs", GIT),
            ("crates/gud-app/src/events.rs", events),
        ])
    };
    assert_eq!(with(&shell, EVENTS), "");
    for (from, to, report) in [
        ("target: Option<String>", "target: String", "events.gud://prompt.target: was"),
        ("STANDARD.encode(line)", "line", "events.gud://output.line: was \"String\", is now \"Vec<u8>\""),
        ("\"gud://output\"", "\"gud://out\"", "events.gud://output: gone"),
        ("Output { id: String, line", "Output { id: u64, line", "events.gud://output.id: was"),
    ] {
        let out = with(&shell, &EVENTS.replace(from, to));
        assert!(out.contains(report), "{from} -> {to} is reported as:\n{out}");
    }
    let forgotten = with(&shell.replace("state.events.send(Event::Prompt(info));", ""), EVENTS);
    assert!(forgotten.contains("events.gud://prompt: gone"), "{forgotten}");
    let unheard = with(&shell.replace("app.emit(event.name(), event.payload())", "()"), EVENTS);
    assert!(unheard.contains("hands the events to the window"), "{unheard}");
}

#[test]
fn a_type_name_with_two_different_definitions_is_reported() {
    let main = ("app/src-tauri/src/main.rs", SHELL);
    let git = ("crates/gud-git/src/ops/mod.rs", GIT);
    // Another crate's private type of that name is nobody's business.
    let other = "#[derive(Serialize)] pub struct Branch { pub id: u64 }";
    assert_eq!(after(&[main, git, ("crates/gud-host/src/lib.rs", other)]), "");
    let both = SHELL.replace("fn slow() {}", "fn slow() -> gud_host::Branch {}");
    let out = after(&[(main.0, &both), git, ("crates/gud-host/src/lib.rs", other)]);
    assert!(out.contains("two different types called `Branch` reach the interface: crates/gud-"), "{out}");
    // Which one is meant cannot be told.
    let vague = SHELL.replace("use gud_git::ops;", "use gud_git::*;").replace("ops::Branch", "Branch");
    let out = after(&[(main.0, &vague), git, ("crates/gud-git/src/lib.rs", other)]);
    assert!(out.contains("`Branch` in app/src-tauri/src/main.rs has different definitions"), "{out}");
}

#[test]
fn what_cannot_be_read_is_reported() {
    for (from, to, report) in [
        ("#[derive(Serialize)]\n    pub enum Kind", "pub enum Kind", "the JSON of `Kind` is not derived"),
        ("Kind,", "chrono::DateTime,", "`DateTime`, which is not defined in the workspace,"),
        ("app.emit(\"gud://output\"", "app.emit(&chosen()", "an event is sent whose name cannot be read"),
        (
            "fn ask(show",
            "fn also() { select! { x = y => app.emit(\"a\", x), } } fn ask(show",
            "select! seems to send",
        ),
    ] {
        let (shell, git) = (SHELL.replace(from, to), GIT.replace(from, to));
        let out = after(&[("app/src-tauri/src/main.rs", &shell), ("crates/gud-git/src/ops/mod.rs", &git)]);
        assert!(out.contains(report), "{from} -> {to} is reported as:\n{out}");
    }
}
