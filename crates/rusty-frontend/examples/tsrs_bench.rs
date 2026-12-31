use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

use oxc_allocator::Allocator;
use oxc_parser::Parser;
use oxc_span::SourceType;
use rusty_frontend::tsrs_expr::TsrsExprContext;
use rusty_frontend::tsrs_types::TsrsTypeIndex;
use rusty_tsrs::{ProjectOptions, TsrsProject};

fn main() {
    let tsconfig = "/Users/dj/Programming/studio/frontend/tsconfig.json";
    let t0 = Instant::now();
    let proj = Arc::new(
        TsrsProject::open(ProjectOptions::for_tsconfig(tsconfig)).expect("open tsrs"),
    );
    println!("open_ms={:.1} files={}", t0.elapsed().as_secs_f64() * 1000.0, proj.source_files().len());

    let files = [
        "/Users/dj/Programming/studio/frontend/src/lib/types.ts",
        "/Users/dj/Programming/studio/frontend/src/features/nowview/drawn.ts",
        "/Users/dj/Programming/studio/frontend/src/features/check/paint.ts",
        "/Users/dj/Programming/studio/frontend/src/features/workspace/store.ts",
        "/Users/dj/Programming/studio/frontend/src/features/scenes/banner-paint.ts",
    ];
    let paths: Vec<std::path::PathBuf> = files.iter().map(std::path::PathBuf::from).collect();
    let allocator = Allocator::default();
    let mut programs = Vec::new();
    for p in &paths {
        let src = std::fs::read_to_string(p).unwrap();
        let st = SourceType::from_path(p).unwrap();
        let ret = Parser::new(&allocator, &src, st).parse();
        assert!(ret.errors.is_empty(), "parse diags: {:?}", ret.errors.len());
        programs.push((p.as_path(), src, ret.program));
    }
    let units: Vec<(&Path, &oxc_ast::ast::Program<'_>)> =
        programs.iter().map(|(p, _, pr)| (*p, pr)).collect();

    let t1 = Instant::now();
    let mut index = TsrsTypeIndex::from_shared(proj.clone());
    let collected = index.collect_from_programs(&units);
    println!("phase1: defs={collected} total={} ms={:.1}", index.len(), t1.elapsed().as_secs_f64()*1000.0);

    for (p, _, pr) in &programs {
        let t2 = Instant::now();
        let ctx = TsrsExprContext::new(proj.clone(), p.to_path_buf());
        ctx.collect_from_program(pr);
        let n_spans = ctx.pending_spans().len();
        let t3 = Instant::now();
        ctx.flush_pending();
        let t4 = Instant::now();
        let mut hits = 0usize;
        for &(s, e) in &ctx.pending_spans() {
            if ctx.expr_type_ir(s, e).is_some() { hits += 1; }
        }
        let t5 = Instant::now();
        println!(
            "phase2 {}: spans={} collect_ms={:.1} flush_ms={:.1} cached={} lookup_hits={}/{} lookup_ms={:.1} errs={}",
            p.file_name().unwrap().to_string_lossy(),
            n_spans,
            (t3-t2).as_secs_f64()*1000.0,
            (t4-t3).as_secs_f64()*1000.0,
            ctx.cached_span_count(),
            hits,
            ctx.pending_spans().len(),
            (t5-t4).as_secs_f64()*1000.0,
            ctx.query_error_count(),
        );
    }
}
