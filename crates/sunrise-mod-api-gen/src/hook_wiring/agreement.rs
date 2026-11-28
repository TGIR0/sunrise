//! Bidirectional agreement check between the hook/host catalog + routes and the actual
//! generated declarations and forwarders (run inside `sunrise-hook-wiring` / `verify-static`,
//! without any checked-in generated snapshot; #3711 Q1).
use crate::{
    Catalog,
    gameplay::{Borrow, GameplayAudit, GameplayPackage, RouteKind, Routing},
    host::HostCallee,
};
use quote::ToTokens;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};
use syn::{Expr, FnArg, ImplItem, Item, TraitItem};

#[derive(Clone, Debug, PartialEq, Eq)]
struct GeneratedForwarder {
    trait_name: String,
    method: String,
    borrow: Borrow,
    arity: usize,
    callee: String,
}

/// Verify bidirectional agreement between:
/// 1. `catalog.hooks` and the generated `Hooks` trait + `HookId` enum in `mod_api_generated.rs`,
/// 2. host areas + `routing` and the generated forwarders in `game_host_generated.rs` for every
///    gameplay package.
pub(super) fn check(root: &Path, routing: &Routing, catalog: &Catalog) -> Result<(), String> {
    let hooks_code = crate::hooks_source(catalog)?;
    verify_hooks_agreement(catalog, &hooks_code)?;

    let areas = crate::host::load(root)?;
    for package in GameplayPackage::ALL {
        let expected = crate::host::host_callees(&areas, package, routing)
            .map_err(|e| format!("{}: {e}", package.domain().key))?;
        let mut audit = GameplayAudit::default();
        let host_body = crate::host::gameplay_forwarders(&areas, package, routing, &mut audit)
            .map_err(|e| format!("{}: {e}", package.domain().key))?;
        if let Some(issue) = audit.issues.first() {
            return Err(format!(
                "{}: {}: {}",
                package.domain().key,
                issue.entry,
                issue.reason
            ));
        }
        let generated_source = format!("mod generated {{\n{host_body}\n}}\n");
        verify_host_forwarders_agreement(package, &expected, &generated_source)?;
    }
    Ok(())
}

fn verify_hooks_agreement(catalog: &Catalog, generated_hooks_code: &str) -> Result<(), String> {
    let file = syn::parse_file(generated_hooks_code)
        .map_err(|e| format!("generated mod_api_generated.rs parse error: {e}"))?;

    let mut hook_id_variants = BTreeSet::new();
    let mut trait_methods = BTreeMap::<String, usize>::new();

    for item in &file.items {
        match item {
            Item::Enum(en) if en.ident == "HookId" => {
                for variant in &en.variants {
                    let name = variant.ident.to_string();
                    if !hook_id_variants.insert(name.clone()) {
                        return Err(format!("HookId: duplicate generated variant {name}"));
                    }
                }
            }
            Item::Trait(tr) if tr.ident == "Hooks" => {
                for member in &tr.items {
                    if let TraitItem::Fn(method) = member {
                        let name = method.sig.ident.to_string();
                        if matches!(
                            name.as_str(),
                            "subscribed" | "register" | "hook_version" | "on_load_complete"
                        ) {
                            continue;
                        }
                        let arity = method
                            .sig
                            .inputs
                            .iter()
                            .filter(|arg| matches!(arg, FnArg::Typed(_)))
                            .count();
                        if trait_methods.insert(name.clone(), arity).is_some() {
                            return Err(format!("Hooks: duplicate generated method {name}"));
                        }
                    }
                }
            }
            _ => {}
        }
    }

    let mut expected_hooks = BTreeSet::new();
    let mut expected_variants = BTreeSet::new();
    for hook in &catalog.hooks {
        if hook.target.starts_with("mod_render::render::") {
            continue;
        }
        if !expected_hooks.insert(hook.name.clone()) {
            return Err(format!("catalog: duplicate hook {}", hook.name));
        }
        let pascal = to_pascal_case(&hook.name);
        expected_variants.insert(pascal.clone());
        if !hook_id_variants.contains(&pascal) {
            return Err(format!(
                "catalog/generated drift: hook {} missing HookId::{pascal}",
                hook.name
            ));
        }
        if !trait_methods.contains_key(&hook.name) {
            return Err(format!(
                "catalog/generated drift: hook {} missing Hooks::{}",
                hook.name, hook.name
            ));
        }
    }

    for extra_variant in hook_id_variants.difference(&expected_variants) {
        return Err(format!(
            "catalog/generated drift: extra generated HookId::{extra_variant} not in catalog"
        ));
    }
    for extra_method in trait_methods.keys() {
        if !expected_hooks.contains(extra_method) {
            return Err(format!(
                "catalog/generated drift: extra generated Hooks::{extra_method} not in catalog"
            ));
        }
    }
    Ok(())
}

fn verify_host_forwarders_agreement(
    package: GameplayPackage,
    expected: &[HostCallee],
    generated_source: &str,
) -> Result<(), String> {
    let library = package.domain().key;
    let file = syn::parse_file(generated_source)
        .map_err(|e| format!("{library}: generated host forwarders parse error: {e}"))?;

    let mut actual = BTreeMap::<String, GeneratedForwarder>::new();
    collect_forwarders(&file.items, &mut actual, library)?;

    let mut expected_map = BTreeMap::<String, &HostCallee>::new();
    for callee in expected {
        if expected_map.insert(callee.label.clone(), callee).is_some() {
            return Err(format!(
                "{library}: duplicate expected host route {}",
                callee.label
            ));
        }
    }

    for (label, exp) in &expected_map {
        let Some(generated) = actual.get(label) else {
            return Err(format!(
                "{library}: catalog/route drift: missing generated forwarder {label}"
            ));
        };
        if generated.method != exp.method {
            return Err(format!(
                "{library}: {label}: method mismatch (expected {}, generated {})",
                exp.method, generated.method
            ));
        }
        if generated.arity != exp.arity {
            return Err(format!(
                "{library}: {label}: arity mismatch (expected {}, generated {})",
                exp.arity, generated.arity
            ));
        }
        if exp.borrow != Borrow::None && generated.borrow != exp.borrow {
            return Err(format!(
                "{library}: {label}: receiver mismatch (expected {:?}, generated {:?})",
                exp.borrow, generated.borrow
            ));
        }
        let expected_callee = expected_callee_path(package, exp);
        if normalize_tokens(&generated.callee) != normalize_tokens(&expected_callee) {
            return Err(format!(
                "{library}: {label}: misrouted forwarder (expected {expected_callee}, generated {})",
                generated.callee
            ));
        }
    }

    for extra in actual.keys() {
        if !expected_map.contains_key(extra) {
            return Err(format!(
                "{library}: catalog/route drift: extra generated forwarder {extra} not in routes"
            ));
        }
    }

    Ok(())
}

fn expected_callee_path(package: GameplayPackage, callee: &HostCallee) -> String {
    let trait_route = matches!(
        callee.kind,
        RouteKind::SharedTrait | RouteKind::SideOperation
    );
    if trait_route {
        format!(
            "<crate::game::{}<'_> as {}>::{}",
            package.game_type(),
            callee.owner,
            callee.method
        )
    } else if callee.owner.contains('<') {
        format!("<{}>::{}", callee.owner, callee.method)
    } else {
        format!("{}::{}", callee.owner, callee.method)
    }
}

fn collect_forwarders(
    items: &[Item],
    out: &mut BTreeMap<String, GeneratedForwarder>,
    library: &str,
) -> Result<(), String> {
    for item in items {
        match item {
            Item::Mod(m) => {
                if let Some((_, inner)) = &m.content {
                    collect_forwarders(inner, out, library)?;
                }
            }
            Item::Impl(imp) => {
                let Some((_, trait_path, _)) = &imp.trait_ else {
                    continue;
                };
                let trait_name = trait_path
                    .segments
                    .last()
                    .map(|s| s.ident.to_string())
                    .unwrap_or_default();
                for member in &imp.items {
                    let ImplItem::Fn(method) = member else {
                        continue;
                    };
                    let name = method.sig.ident.to_string();
                    let label = format!("{trait_name}::{name}");
                    let borrow = match method.sig.receiver() {
                        None => Borrow::None,
                        Some(r) if r.reference.is_some() && r.mutability.is_some() => {
                            Borrow::Mutable
                        }
                        Some(r) if r.reference.is_some() => Borrow::Shared,
                        Some(_) => Borrow::None,
                    };
                    let arity = method
                        .sig
                        .inputs
                        .iter()
                        .filter(|arg| matches!(arg, FnArg::Typed(_)))
                        .count();
                    let callee = extract_callee(&method.block.stmts)
                        .ok_or_else(|| format!("{library}: {label}: could not extract callee"))?;
                    if out
                        .insert(
                            label.clone(),
                            GeneratedForwarder {
                                trait_name: trait_name.clone(),
                                method: name,
                                borrow,
                                arity,
                                callee,
                            },
                        )
                        .is_some()
                    {
                        return Err(format!("{library}: duplicate generated forwarder {label}"));
                    }
                }
            }
            _ => {}
        }
    }
    Ok(())
}

fn extract_callee(stmts: &[syn::Stmt]) -> Option<String> {
    fn walk_expr(expr: &Expr) -> Option<String> {
        match expr {
            Expr::Call(call) => Some(call.func.to_token_stream().to_string()),
            Expr::Block(block) => extract_callee(&block.block.stmts),
            Expr::Return(ret) => ret.expr.as_deref().and_then(walk_expr),
            Expr::Group(g) => walk_expr(&g.expr),
            Expr::Paren(p) => walk_expr(&p.expr),
            Expr::Try(t) => walk_expr(&t.expr),
            Expr::Unsafe(u) => extract_callee(&u.block.stmts),
            _ => None,
        }
    }
    for stmt in stmts.iter().rev() {
        match stmt {
            syn::Stmt::Expr(expr, _) => {
                if let Some(found) = walk_expr(expr) {
                    return Some(found);
                }
            }
            syn::Stmt::Local(local) => {
                if let Some(init) = &local.init
                    && let Some(found) = walk_expr(&init.expr)
                {
                    return Some(found);
                }
            }
            _ => {}
        }
    }
    None
}

fn normalize_tokens(text: &str) -> String {
    text.chars().filter(|c| !c.is_whitespace()).collect()
}

fn to_pascal_case(snake: &str) -> String {
    snake
        .split('_')
        .filter(|part| !part.is_empty())
        .map(|part| {
            let mut chars = part.chars();
            match chars.next() {
                Some(first) => first.to_ascii_uppercase().to_string() + chars.as_str(),
                None => String::new(),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_callees() -> Vec<HostCallee> {
        vec![
            HostCallee {
                label: "AlphaHost::alpha".into(),
                owner: "::sunrise_gameplay_common::game::alpha::AlphaExt<'_>".into(),
                method: "alpha".into(),
                kind: RouteKind::SharedTrait,
                borrow: Borrow::Shared,
                arity: 1,
            },
            HostCallee {
                label: "BetaHost::beta".into(),
                owner: "::sunrise_gameplay_common::game::beta::BetaExt<'_>".into(),
                method: "beta".into(),
                kind: RouteKind::SharedTrait,
                borrow: Borrow::Shared,
                arity: 1,
            },
        ]
    }

    #[test]
    fn agreement_check_catches_swapped_routes_even_with_equal_counts() {
        let expected = sample_callees();
        // Counts are identical (2 expected, 2 generated), but AlphaHost::alpha and BetaHost::beta
        // have their routed owners swapped!
        let swapped_generated = r#"
mod generated {
    impl mod_api::AlphaHost for crate::game::ServerGame<'_> {
        fn alpha(&self, x: i32) {
            <crate::game::ServerGame<'_> as ::sunrise_gameplay_common::game::beta::BetaExt<'_>>::alpha(self, x)
        }
    }
    impl mod_api::BetaHost for crate::game::ServerGame<'_> {
        fn beta(&self, x: i32) {
            <crate::game::ServerGame<'_> as ::sunrise_gameplay_common::game::alpha::AlphaExt<'_>>::beta(self, x)
        }
    }
}
"#;
        let err =
            verify_host_forwarders_agreement(GameplayPackage::Server, &expected, swapped_generated)
                .unwrap_err();
        assert!(
            err.contains("AlphaHost::alpha") && err.contains("misrouted"),
            "expected misrouted AlphaHost::alpha, got: {err}"
        );
    }

    #[test]
    fn agreement_check_passes_when_routes_match_and_fails_on_missing_or_extra() {
        let expected = sample_callees();
        let matching = r#"
mod generated {
    impl mod_api::AlphaHost for crate::game::ServerGame<'_> {
        fn alpha(&self, x: i32) {
            <crate::game::ServerGame<'_> as ::sunrise_gameplay_common::game::alpha::AlphaExt<'_>>::alpha(self, x)
        }
    }
    impl mod_api::BetaHost for crate::game::ServerGame<'_> {
        fn beta(&self, x: i32) {
            <crate::game::ServerGame<'_> as ::sunrise_gameplay_common::game::beta::BetaExt<'_>>::beta(self, x)
        }
    }
}
"#;
        verify_host_forwarders_agreement(GameplayPackage::Server, &expected, matching).unwrap();

        let missing = r#"
mod generated {
    impl mod_api::AlphaHost for crate::game::ServerGame<'_> {
        fn alpha(&self, x: i32) {
            <crate::game::ServerGame<'_> as ::sunrise_gameplay_common::game::alpha::AlphaExt<'_>>::alpha(self, x)
        }
    }
}
"#;
        let err = verify_host_forwarders_agreement(GameplayPackage::Server, &expected, missing)
            .unwrap_err();
        assert!(
            err.contains("BetaHost::beta") && err.contains("missing"),
            "got: {err}"
        );
    }
}
