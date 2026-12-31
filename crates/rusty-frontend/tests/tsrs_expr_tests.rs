//! Offline integration tests for [`rusty_frontend::tsrs_expr::TsrsExprContext`] (Phase 2 batched expression
//! types). Runs against the tiny checked-in fixture `tests/fixtures/expr-types-project` (plain TS, stub-free,
//! no `node_modules`) plus one shared in-process tsrs session.

use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

use oxc_allocator::Allocator;
use oxc_ast::ast::{BindingPatternKind, Declaration, Expression, Program, Statement};
use oxc_span::GetSpan;
use rusty_frontend::lower_types::lower_ts_type;
use rusty_frontend::parser::{SourceFile, parse_ast};
use rusty_frontend::tsrs_expr::TsrsExprContext;
use rusty_ir::TypeIR;
use rusty_tsrs::TsrsProject;

fn fixture_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/expr-types-project")
}

fn types_file() -> PathBuf {
    fixture_dir().join("src/types.ts")
}

fn usage_file() -> PathBuf {
    fixture_dir().join("src/usage.ts")
}

fn project() -> &'static Arc<TsrsProject> {
    static PROJECT: OnceLock<Arc<TsrsProject>> = OnceLock::new();
    PROJECT.get_or_init(|| {
        Arc::new(
            TsrsProject::open_tsconfig(fixture_dir().join("tsconfig.json"))
                .expect("fixture tsconfig opens in tsrs"),
        )
    })
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap()
}

fn find_once(text: &str, needle: &str) -> u32 {
    let matches: Vec<usize> = text.match_indices(needle).map(|(i, _)| i).collect();
    assert_eq!(
        matches.len(),
        1,
        "expected exactly one occurrence of {needle:?}, found {} at {matches:?}",
        matches.len()
    );
    matches[0] as u32
}

fn find_span(text: &str, needle: &str) -> (u32, u32) {
    let s = find_once(text, needle);
    (s, s + needle.len() as u32)
}

fn usage_context() -> TsrsExprContext {
    TsrsExprContext::new(Arc::clone(project()), usage_file())
}

/// Parse the fixture `usage.ts` in-scope and hand the `Program` to `f` (the arena-allocated program
/// borrows the allocator/source, so it cannot outlive this call).
fn with_usage_program<R>(f: impl FnOnce(&Program<'_>) -> R) -> R {
    let allocator = Allocator::default();
    let source = read(&usage_file());
    let path = usage_file().to_string_lossy().into_owned();
    let source_file = SourceFile::new(&path, &source);
    let (program, diags) = parse_ast(&allocator, &source_file);
    assert!(diags.is_empty(), "fixture usage.ts must parse cleanly: {diags:?}");
    f(&program)
}

/// Find the span of a top-level `export const <name> = (arrow) => ...` initializer in the fixture.
fn top_level_arrow_span(program: &Program<'_>, name: &str) -> (u32, u32) {
    for stmt in &program.body {
        let Statement::ExportNamedDeclaration(export) = stmt else {
            continue;
        };
        let Some(Declaration::VariableDeclaration(decl)) = &export.declaration else {
            continue;
        };
        for declarator in &decl.declarations {
            let is_named = matches!(
                &declarator.id.kind,
                BindingPatternKind::BindingIdentifier(id) if id.name == name
            );
            if is_named && let Some(Expression::ArrowFunctionExpression(arrow)) = &declarator.init
            {
                let span = arrow.span();
                return (span.start, span.end);
            }
        }
    }
    panic!("no top-level arrow const named {name:?} in fixture usage.ts")
}

#[test]
fn member_expression_spans_resolve_to_number() {
    let ctx = usage_context();
    let src = read(&usage_file());

    // `p.x * k` inside `scaled`: the exact `p.x` PropertyAccessExpression span is a number.
    let (px_s, _) = find_span(&src, "p.x * k");
    assert_eq!(ctx.expr_type_ir(px_s, px_s + 3), Some(TypeIR::Number));

    // Same for `p.y * k`.
    let (py_s, _) = find_span(&src, "p.y * k");
    assert_eq!(ctx.expr_type_ir(py_s, py_s + 3), Some(TypeIR::Number));

    // A call expression resolves to its return type: `f(1, "ok")` returns boolean.
    let (call_s, call_e) = find_span(&src, "f(1, \"ok\")");
    assert_eq!(ctx.expr_type_ir(call_s, call_e), Some(TypeIR::Bool));
}

#[test]
fn runtime_shim_overrides_map_stdlib_constructs() {
    let ctx = usage_context();
    let src = read(&usage_file());

    // `new Date()` resolves structurally to the TS `Date` interface (dozens of methods). The runtime
    // override must map it to the Rusty shim name codegen recognizes (`JsDate`) instead of a giant
    // method InlineStruct.
    let (s, e) = find_span(&src, "new Date()");
    assert_eq!(
        ctx.expr_type_ir(s, e),
        Some(TypeIR::Named("JsDate".to_string())),
        "`new Date()` must lower to the JsDate runtime shim"
    );
}

#[test]
fn point_parameter_and_reference_resolve_to_named_point() {
    let ctx = usage_context();
    let src = read(&usage_file());

    // Parameter binding `p: Point` in `scaled(p: Point, k: number)`.
    let anchor = find_once(&src, "scaled(p: Point");
    let p_start = anchor + "scaled(".len() as u32;
    let param_ty = ctx.expr_type_ir(p_start, p_start + 1);
    assert_eq!(
        param_ty,
        Some(TypeIR::Named("Point".to_string())),
        "parameter `p` should resolve to the canonical named type Point"
    );

    // Value reference to the imported annotated const `origin` (declared `Point`) in `home`'s initializer.
    let (home_s, _) = find_span(&src, "export const home: Point = origin;");
    let origin_start = home_s + "export const home: Point = ".len() as u32;
    assert_eq!(
        ctx.expr_type_ir(origin_start, origin_start + "origin".len() as u32),
        Some(TypeIR::Named("Point".to_string())),
        "reference to annotated const `origin` should carry Named(Point)"
    );
}

#[test]
fn nullable_union_parameter_resolves_to_option_string() {
    let ctx = usage_context();
    let src = read(&usage_file());

    // Parameter `n: NullableLabel` (= `string | null`) resolves to Option(String).
    let anchor = find_once(&src, "labelOr(n: NullableLabel");
    let n_start = anchor + "labelOr(".len() as u32;
    let ty = ctx.expr_type_ir(n_start, n_start + 1);
    assert_eq!(
        ty,
        Some(TypeIR::Option(Box::new(TypeIR::String))),
        "`string | null` parameter must lower to Option(String), got {ty:?}"
    );
}

#[test]
fn callback_param_convention_matches_syntactic_lowering() {
    // Syntactic baseline: lower the `BinaryPredicate` type alias annotation with the existing frontend
    // lowering (the convention Phase 2 must match).
    let syntactic = {
        let allocator = Allocator::default();
        let source = read(&types_file());
        let path = types_file().to_string_lossy().into_owned();
        let source_file = SourceFile::new(&path, &source);
        let (program, diags) = parse_ast(&allocator, &source_file);
        assert!(diags.is_empty(), "fixture types.ts must parse cleanly: {diags:?}");
        let mut found = None;
        for stmt in &program.body {
            // Exported aliases arrive wrapped in `export type ... = ...`.
            let alias = match stmt {
                Statement::TSTypeAliasDeclaration(alias) => Some(alias),
                Statement::ExportNamedDeclaration(export) => {
                    export.declaration.as_ref().and_then(|decl| match decl {
                        Declaration::TSTypeAliasDeclaration(alias) => Some(alias),
                        _ => None,
                    })
                }
                _ => None,
            };
            if let Some(alias) = alias
                && alias.id.name == "BinaryPredicate"
            {
                found = Some(lower_ts_type(&alias.type_annotation));
            }
        }
        found.expect("BinaryPredicate alias in fixture types.ts")
    };
    assert_eq!(
        syntactic,
        TypeIR::Callback {
            params: vec![TypeIR::Number, TypeIR::Option(Box::new(TypeIR::String))],
            ret: Box::new(TypeIR::Bool),
        },
        "sanity: syntactic lowering of the fixture annotation"
    );

    // tsrs side: the inline arrow `inlineArrow` has the identical signature; its resolved Callback must
    // equal the syntactic lowering exactly (flat one-TypeIR-per-argument list, optional param wrapped).
    let arrow_span = with_usage_program(|program| top_level_arrow_span(program, "inlineArrow"));
    let ctx = usage_context();
    let tsrs_cb = ctx.expr_type_ir(arrow_span.0, arrow_span.1);
    assert_eq!(
        tsrs_cb,
        Some(syntactic),
        "tsrs-resolved arrow Callback must match lower_ts_type(TSFunctionType)"
    );

    // Single-parameter convention: codegen (`emit_types::type_ir_to_rust_impl`) passes a lone callback
    // param directly instead of wrapping it in a tuple, so `params` stays a flat single entry.
    let single_span = with_usage_program(|program| top_level_arrow_span(program, "singleArg"));
    let single_cb = ctx.expr_type_ir(single_span.0, single_span.1);
    match single_cb {
        Some(TypeIR::Callback { params, ret }) => {
            assert_eq!(params.len(), 1, "single param must stay unwrapped: {params:?}");
            assert!(
                !matches!(params[0], TypeIR::Tuple(_)),
                "single param must not be tuple-wrapped: {params:?}"
            );
            assert_eq!(params[0], TypeIR::Named("Point".to_string()));
            assert_eq!(*ret, TypeIR::Number);
        }
        other => panic!("expected Callback for singleArg arrow, got {other:?}"),
    }
}

#[test]
fn missing_and_non_exact_spans_return_none() {
    let ctx = usage_context();
    let src = read(&usage_file());

    // A comment span has no tsrs AST node; the position fallback reports exactSpanMatch=false and the
    // context must yield None (legacy fallback wins).
    let (comment_s, comment_e) = find_span(&src, "NOTE: comments carry no type information");
    assert_eq!(ctx.expr_type_ir(comment_s, comment_e), None);
    // Negative results are cached: a second call stays None without re-querying.
    assert_eq!(ctx.expr_type_ir(comment_s, comment_e), None);

    // A span at the very end of the file (trailing whitespace) also yields None rather than panicking.
    let end = src.len() as u32;
    assert_eq!(ctx.expr_type_ir(end.saturating_sub(1), end), None);
}

#[test]
fn collect_from_program_batch_resolves_registered_spans() {
    let ctx = usage_context();
    with_usage_program(|program| ctx.collect_from_program(program));

    assert!(
        !ctx.pending_spans().is_empty(),
        "pre-pass must register spans of interest"
    );
    ctx.flush_pending();
    assert!(
        ctx.pending_spans().is_empty(),
        "flush clears pending registrations"
    );
    assert!(ctx.cached_span_count() > 0, "flush caches resolved spans");
    assert_eq!(ctx.query_error_count(), 0, "batch queries must not error");

    // The pre-pass covered `p.x` (member expression) even though nothing queried it explicitly.
    let src = read(&usage_file());
    let (px_s, _) = find_span(&src, "p.x * k");
    assert_eq!(ctx.expr_type_ir(px_s, px_s + 3), Some(TypeIR::Number));

    // Re-flushing with everything cached performs no new work.
    let before = ctx.cached_span_count();
    ctx.flush_pending();
    assert_eq!(ctx.cached_span_count(), before);
}

#[test]
fn for_project_opens_shared_project_helper() {
    // The factory the main agent uses in `parse_project`: finds `<dir>/tsconfig.json`.
    let opened = TsrsExprContext::for_project(&fixture_dir());
    assert!(opened.is_some(), "fixture dir has tsconfig.json");
    // Missing dirs yield None (whole-project legacy fallback signal), never a panic.
    assert!(TsrsExprContext::for_project(Path::new("/nonexistent/rusty-fixture")).is_none());
}
