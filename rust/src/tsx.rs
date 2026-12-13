//! Local TypeScript/JSX compiler for user interface plugins.
use std::path::{Path, PathBuf};
use oxc::{allocator::Allocator, ast::{AstKind, ast::{Statement, ImportDeclarationSpecifier, ModuleExportName}}, codegen::Codegen, parser::Parser, semantic::SemanticBuilder, span::{GetSpan, SourceType}, transformer::{JsxOptions, JsxRuntime, TransformOptions, Transformer}};

#[derive(serde::Serialize)]
pub struct Compiled { pub name: String, pub code: Option<String>, pub css: Option<String>, pub error: Option<String> }

pub fn is_source(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    !name.ends_with(".d.ts") && [".tsx", ".ts", ".jsx"].iter().any(|ext| name.ends_with(ext))
}
pub fn folder_entry(dir: &Path) -> Option<PathBuf> {
    ["index.tsx", "index.ts", "index.jsx", "index.js"].iter().map(|name| dir.join(name)).find(|p| p.is_file())
}
fn refusal(text: &str) -> bool {
    let t = text.to_ascii_lowercase();
    let compact: String = t.chars().filter(|c| c.is_ascii_alphanumeric()).collect();
    ["massdm", "dmall", "massmessage", "massping", "messageallfriends", "gettoken", "authtoken", "tokenstore", "dmbomb", "floodpanel"].iter().any(|n| compact.contains(n)) ||
        (["sendmessage", "/messages", "/users/@me/channels"].iter().any(|n| t.contains(n)) && ["friend", "relationship", "guildmember", "getmembers", "privatechannel"].iter().any(|n| t.contains(n)))
}
pub fn compile_plugin(path: &Path) -> Compiled {
    let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let result = (|| {
        let entry = if path.is_dir() { folder_entry(path).ok_or("Index introuvable")? } else { path.to_owned() };
        if std::fs::metadata(&entry).map_err(|e| e.to_string())?.len() > 1024*1024 { return Err("Fichier trop volumineux".into()); }
        let source = std::fs::read_to_string(&entry).map_err(|e| e.to_string())?;
        if refusal(&name) || refusal(&source) { return Err("Plugin bloqué : envoi de messages en masse ou accès aux identifiants".into()); }
        compile(&source, &entry)
    })();
    match result {
        Ok((code, css)) => Compiled { name, code: Some(code), css: Some(css).filter(|s| !s.is_empty()), error: None },
        Err(error) => Compiled { name, code: None, css: None, error: Some(error) }
    }
}
fn compile(source: &str, path: &Path) -> Result<(String,String), String> {
    let alloc = Allocator::default();
    let source_type = match path.extension().and_then(|v| v.to_str()).unwrap_or("").to_ascii_lowercase().as_str() { "tsx" => SourceType::tsx(), "ts" => SourceType::ts(), _ => SourceType::jsx() };
    let parsed = Parser::new(&alloc, source, source_type).parse();
    if let Some(e) = parsed.diagnostics.first() { return Err(format!("Syntaxe : {e}")); }
    let mut program = parsed.program;
    let scoping = SemanticBuilder::new().with_excess_capacity(2.0).with_enum_eval(true).build(&program).semantic.into_scoping();
    let options = TransformOptions { jsx: JsxOptions { runtime: JsxRuntime::Classic, pragma: Some("React.createElement".into()), pragma_frag: Some("React.Fragment".into()), ..Default::default() }, ..Default::default() };
    let transformed = Transformer::new(&alloc, path, &options).build_with_scoping(scoping, &mut program);
    if let Some(e) = transformed.diagnostics.first() { return Err(e.to_string()); }
    let js = Codegen::new().build(&program).code;
    let a = Allocator::default();
    let parsed = Parser::new(&a, &js, SourceType::mjs()).parse();
    if let Some(e) = parsed.diagnostics.first() { return Err(e.to_string()); }
    let semantic = SemanticBuilder::new().with_build_nodes(true).build(&parsed.program).semantic;
    let mut edits = Vec::<(u32,u32,String)>::new();
    let mut css = String::new();
    let mut default_export = false;
    for (i, stmt) in parsed.program.body.iter().enumerate() {
        match stmt {
            Statement::ImportDeclaration(decl) => {
                let spec = decl.source.value.as_str().unwrap_or("");
                if spec.starts_with("./") && spec.ends_with(".css") && decl.specifiers.as_ref().is_none_or(|s| s.is_empty()) {
                    let root = path.parent().ok_or("Dossier introuvable")?.canonicalize().map_err(|e| e.to_string())?;
                    let target = root.join(spec).canonicalize().map_err(|e| e.to_string())?;
                    if !target.starts_with(&root) { return Err("Import CSS hors du dossier".into()); }
                    if std::fs::metadata(&target).map_err(|e| e.to_string())?.len() > 1024*1024 { return Err("CSS trop volumineux".into()); }
                    css.push_str(&std::fs::read_to_string(target).map_err(|e| e.to_string())?); css.push('\n');
                    edits.push((decl.span.start,decl.span.end,String::new())); continue;
                }
                if !["@utils/types", "@utils/constants", "@webpack/common", "react", "React", "@api/Settings", "@api/Styles", "@api/Notifications", "@api/ContextMenu"].contains(&spec) { return Err(format!("Import non pris en charge : {spec}")); }
                let var = format!("__ac_import_{i}");
                edits.push((decl.span.start, decl.span.end, format!("const {var}=require({});", serde_json::to_string(spec).unwrap())));
                for binding in decl.specifiers.iter().flatten() {
                    let (local,access) = match binding {
                        ImportDeclarationSpecifier::ImportDefaultSpecifier(b) => (&b.local,format!("({var}.default??{var})")),
                        ImportDeclarationSpecifier::ImportNamespaceSpecifier(b) => (&b.local,var.clone()),
                        ImportDeclarationSpecifier::ImportSpecifier(b) => {
                            let key = match &b.imported { ModuleExportName::IdentifierName(n)=>n.name.to_string(), ModuleExportName::IdentifierReference(n)=>n.name.to_string(), ModuleExportName::StringLiteral(n)=>n.value.as_str().unwrap_or("").into() };
                            (&b.local, format!("{var}[{}]",serde_json::to_string(&key).unwrap()))
                        }
                    };
                    if let Some(symbol) = local.symbol_id.get() {
                        for reference in semantic.symbol_references(symbol) {
                            let node = reference.node_id();
                            let span = semantic.nodes().get_node(node).kind().span();
                            let shorthand = matches!(semantic.nodes().parent_kind(node),AstKind::ObjectProperty(p) if p.shorthand);
                            edits.push((span.start,span.end,if shorthand { format!("{}:{access}",local.name) } else { access.clone() }));
                        }
                    }
                }
            }
            Statement::ExportDefaultDeclaration(decl) => { default_export = true; edits.push((decl.span.start, decl.declaration.span().start,"module.exports.default=".into())); }
            Statement::ExportDeclaration(_) | Statement::ExportNamedDeclaration(_) | Statement::ExportFromDeclaration(_) | Statement::ExportAllDeclaration(_) => return Err("Utilisez export default pour définir le plugin".into()),
            _ => {}
        }
    }
    if !default_export { return Err("Le plugin doit fournir export default".into()); }
    edits.sort_by(|a,b| b.0.cmp(&a.0).then(b.1.cmp(&a.1)));
    let mut result = js;
    for (start,end,text) in edits { result.replace_range(start as usize..end as usize,&text); }
    result.push_str("\n;if(module.exports.default && typeof module.exports.default==='object' && module.exports.default.enabledByDefault===undefined)module.exports.default.enabledByDefault=true;\n");
    Ok((result,css))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn transforms_jsx_and_types() {
        let (code, _) = compile(r#"import definePlugin from '@utils/types'; import { React } from '@webpack/common'; const title: string = 'Demo'; export default definePlugin({ name: title, start(){ return <div>{title}</div>; } });"#, Path::new("test.tsx")).unwrap();
        assert!(code.contains("createElement")); assert!(code.contains("module.exports.default=")); assert!(!code.contains("import ")); assert!(!code.contains(": string"));
    }
    #[test] fn abusive_plugins_refused() { assert!(refusal("MassDM")); assert!(refusal("getToken()")); assert!(!refusal("export default {name:'Interface'}")); }
}
