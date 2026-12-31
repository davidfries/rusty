//! Batched per-file expression type resolution backed by [`rusty_tsrs`] (Phase 2 of the tsrs integration).
//!
//! [`TsrsExprContext`] wraps one [`TsrsProject`] (one tsrs session/snapshot, shared across every file of a
//! `parse_project` run) plus one source file, and caches `(span.start, span.end) -> Option<TypeIR>` so the
//! lowering pass can replace ad-hoc frontend inference (`infer_type_from_expr`, `infer_hook_state_type`, ...)
//! with real checker-resolved types:
//!
//! - **Batch first:** [`TsrsExprContext::collect_from_program`] walks an oxc `Program` once and registers the
//!   spans of interest (binding identifiers, declarator initializers, return operands, member/call/new nodes,
//!   arrow/function expressions, JSX attribute expressions); [`TsrsExprContext::flush_pending`] then resolves
//!   them in one batched [`TsrsProject::types_at_spans`] call per chunk.
//! - **Lazy on demand:** [`TsrsExprContext::expr_type_ir`] fetches (and caches) a single span if it was never
//!   queried, so un-annotated call sites keep working without a pre-pass.
//! - **Strict fallback policy:** a span yields `None` when tsrs has no exact AST node for it
//!   (`NodeTypeMatch::exact_span_match == false`), when the resolved kind is unusable (`any`/`unknown`/
//!   `never`/unexpanded `typeParameter`/...), or when the structural conversion degenerates to `Any`/
//!   `JsonValue`. Callers must fall back to legacy inference on `None` — never overwrite a concrete legacy
//!   type with tsrs `Any` (see `docs/TSRS_INTEGRATION.md` §6 fallback rules).
//!
//! Conversion reuses [`TsrsProject::to_type_ir`] (canonical `Named` dedup via the named-type registry, union
//! nullability → `TypeIR::Option`, call signatures → `TypeIR::Callback { params, ret }` with one flat entry
//! per declared argument — matching `lower_types::lower_ts_type` for `TSFunctionType` and the codegen
//! convention in `emit_types::type_ir_to_rust_impl`, which passes a single callback param directly instead of
//! wrapping it in a tuple). On top of that, [`runtime_type_override`] maps standard-library interfaces whose
//! structural shape would otherwise explode into giant method `InlineStruct`s (`Date`, `RegExp`, `Error`,
//! bare `Map`/`Set`, `Promise`) onto the Rusty runtime shim names codegen already recognizes.
//!
//! The context is *not* `Sync` (interior mutability via `RefCell`); create one per source file inside the
//! single-threaded lowering loop and share the single `Arc<TsrsProject>` across all of them.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use oxc_ast::ast::{
    Argument, ArrayExpressionElement, BindingPattern, BindingPatternKind, ChainElement,
    Expression, FormalParameters, ObjectPropertyKind, SimpleAssignmentTarget, Statement,
    VariableDeclaration,
};
use oxc_span::GetSpan;
use rusty_ir::TypeIR;
use rusty_tsrs::{NodeTypeMatch, ResolvedType, TsrsProject, TypeKind, TypeSummary, is_user_named_reference};

/// Spans per upstream `types_at_spans` batch call. Smaller than the provider's internal position chunk so a
/// partially failed response array cannot silently misalign more results than necessary (misalignment is
/// detected and retried per-span anyway, see [`TsrsExprContext::fetch_spans`]).
const SPAN_BATCH_CHUNK: usize = 512;

/// Process-global registry of tsrs snapshots whose canonical named-type index has already been built, keyed
/// by [`TsrsProject::snapshot_id`]. Prevents repeating the (memo-warm but O(files)) export sweep every time a
/// new per-file [`TsrsExprContext`] is constructed during one `parse_project` run.
static INDEXED_SNAPSHOTS: OnceLock<Mutex<HashSet<u64>>> = OnceLock::new();

fn indexed_snapshots() -> &'static Mutex<HashSet<u64>> {
    INDEXED_SNAPSHOTS.get_or_init(|| Mutex::new(HashSet::new()))
}

/// Per-source-file cache of tsrs-resolved expression types for one [`TsrsProject`].
///
/// See the [module docs](self) for the batching/fallback contract. Query methods take `&self` (cache state is
/// interior-mutable); construction and AST pre-collection are also `&self` so a context can be built once and
/// reused across lowering passes of the same file.
pub struct TsrsExprContext {
    project: Arc<TsrsProject>,
    file: PathBuf,
    /// `(start, end) -> Some(TypeIR)` when usable, `None` when queried but deliberately unusable
    /// (negative entries are cached too so repeated lowering passes never re-query tsrs).
    cache: RefCell<HashMap<(u32, u32), Option<TypeIR>>>,
    /// Registered-but-not-yet-queried spans (deduplicated through `pending_seen`).
    pending: RefCell<Vec<(u32, u32)>>,
    pending_seen: RefCell<HashSet<(u32, u32)>>,
    query_errors: Cell<usize>,
    /// Remaining lazy full-structural span lookups allowed for this file. Summary pre-batching is
    /// cheap and does not consume this budget; only explicit `expr_type_ir` cache misses do.
    lazy_budget: Cell<usize>,
}

impl TsrsExprContext {
    /// Build a context for `file` against a shared open [`TsrsProject`].
    ///
    /// Best-effort primes the project-wide canonical named-type registry
    /// ([`TsrsProject::index_named_types_in_files`]) over the snapshot's project source files (skipping
    /// bundled libs, `node_modules` and `.d.ts` files) exactly once per snapshot, so references like `Point`
    /// resolve to `TypeIR::Named("Point")` instead of duplicated inline structs. Indexing failures are
    /// swallowed (structural fallback still works via `symbol_name`).
    pub fn new(project: Arc<TsrsProject>, file: PathBuf) -> Self {
        ensure_named_type_index(&project);
        Self {
            project,
            file,
            cache: RefCell::new(HashMap::new()),
            pending: RefCell::new(Vec::new()),
            pending_seen: RefCell::new(HashSet::new()),
            query_errors: Cell::new(0),
            lazy_budget: Cell::new(default_lazy_budget()),
        }
    }

    /// Open helper: find `tsconfig.json` in `project_dir` (or its `frontend/` subdirectory, the Studio
    /// monorepo-root layout) and open a [`TsrsProject`], or `None` when unavailable/unopenable so callers
    /// fall back to legacy inference for the whole project.
    pub fn for_project(project_dir: &Path) -> Option<Arc<TsrsProject>> {
        let candidates = [
            project_dir.join("tsconfig.json"),
            project_dir.join("frontend").join("tsconfig.json"),
        ];
        for candidate in candidates {
            if candidate.is_file()
                && let Ok(project) = TsrsProject::open(rusty_tsrs::ProjectOptions {
                    max_depth: 3,
                    max_nodes_per_type: 120,
                    max_properties: 64,
                    max_signatures: 4,
                    ..rusty_tsrs::ProjectOptions::for_tsconfig(&candidate)
                })
            {
                return Some(Arc::new(project));
            }
        }
        None
    }

    pub fn project(&self) -> &Arc<TsrsProject> {
        &self.project
    }

    pub fn file(&self) -> &Path {
        &self.file
    }

    /// Number of spans currently holding a cached result (including negative entries).
    pub fn cached_span_count(&self) -> usize {
        self.cache.borrow().len()
    }

    /// Count of tsrs query failures observed so far (batch misalignment fallbacks count as success when the
    /// per-span retry succeeds; only hard per-span errors increment this).
    pub fn query_error_count(&self) -> usize {
        self.query_errors.get()
    }

    /// Register one byte span (UTF-8 offsets from an oxc `Span`) for batched resolution at
    /// [`TsrsExprContext::flush_pending`]. Duplicates are ignored until flushed.
    pub fn register_span(&self, start: u32, end: u32) {
        let key = (start, end);
        let mut seen = self.pending_seen.borrow_mut();
        if seen.insert(key) {
            self.pending.borrow_mut().push(key);
        }
    }

    /// Walk an oxc `Program` once and register the spans of interest for [`TsrsExprContext::flush_pending`]:
    /// binding identifiers (parameters, declarators, catch/for-of bindings), declarator initializers, return
    /// and throw operands, member/call/new node spans (property types / call return types), arrow and function
    /// expression nodes (call-signature `Callback` types including their exact return unions), statement-level
    /// expressions, and JSX attribute expressions. Pure literal leaves are skipped (legacy inference already
    /// handles them, and it keeps batches small). Statements/expressions outside the covered shapes simply
    /// fall back to legacy inference or lazy [`TsrsExprContext::expr_type_ir`] lookups.
    pub fn collect_from_program(&self, program: &oxc_ast::ast::Program<'_>) {
        self.register_stmts(&program.body);
    }

    /// Spans registered since the last flush (debugging/metrics aid).
    pub fn pending_spans(&self) -> Vec<(u32, u32)> {
        self.pending.borrow().clone()
    }

    /// Batch-query `spans` against tsrs once (chunked, alignment-guarded) and cache the converted `TypeIR`s.
    /// Already-cached spans are skipped; duplicates within `spans` are collapsed.
    pub fn query_spans(&self, spans: &[(u32, u32)]) {
        let mut unique: Vec<(u32, u32)> = Vec::new();
        {
            let cache = self.cache.borrow();
            let mut seen_local: HashSet<(u32, u32)> = HashSet::new();
            for &span in spans {
                if cache.contains_key(&span) || !seen_local.insert(span) {
                    continue;
                }
                unique.push(span);
            }
        }
        if unique.is_empty() {
            return;
        }
        let fetched = self.fetch_spans(&unique);
        self.cache.borrow_mut().extend(fetched);
    }

    /// Resolve every span registered via [`TsrsExprContext::register_span`] /
    /// [`TsrsExprContext::collect_from_program`] in one batched pass, then clear the pending list.
    pub fn flush_pending(&self) {
        let pending = std::mem::take(&mut *self.pending.borrow_mut());
        self.pending_seen.borrow_mut().clear();
        if pending.is_empty() {
            return;
        }
        self.query_summaries(&pending);
    }

    /// Fast summary pre-batch: resolves `type_summaries_at_spans` (no deep `ResolvedType` property
    /// expansion — milliseconds per file even at 7,000 spans) and caches only spans whose summary
    /// converts confidently to `TypeIR` (primitives, simple array/optional unions, named user types).
    /// Unresolved/inconclusive spans stay UN-cached so an explicit later `expr_type_ir` lookup can still
    /// fetch the full structural type on demand (subject to `lazy_budget`).
    pub fn query_summaries(&self, spans: &[(u32, u32)]) {
        const SUMMARY_CHUNK: usize = 2_000;
        let mut unique = Vec::new();
        {
            let cache = self.cache.borrow();
            let mut seen = HashSet::new();
            for &sp in spans {
                if !cache.contains_key(&sp) && seen.insert(sp) {
                    unique.push(sp);
                }
            }
        }
        for chunk in unique.chunks(SUMMARY_CHUNK) {
            let Ok(sums) = self.project.type_summaries_at_spans(&self.file, chunk) else {
                continue;
            };
            if sums.len() != chunk.len() {
                continue;
            }
            let mut cache = self.cache.borrow_mut();
            for (&sp, sum) in chunk.iter().zip(sums.iter()) {
                if let Some(ir) = summary_to_type_ir(sum) {
                    cache.insert(sp, Some(ir));
                }
            }
        }
    }

    /// Resolved `TypeIR` for the exact byte span `start..end`, or `None` when tsrs cannot supply a usable
    /// type (no exact AST node match, unusable kind, degenerate `Any`/`JsonValue` conversion, or query
    /// error) — callers must fall back to legacy inference in that case.
    ///
    /// Fetches and caches lazily when the span was never queried before; hits the cache otherwise
    /// (negative results included, so a known-unusable span is never re-queried).
    pub fn expr_type_ir(&self, start: u32, end: u32) -> Option<TypeIR> {
        {
            let cache = self.cache.borrow();
            if let Some(hit) = cache.get(&(start, end)) {
                return hit.clone();
            }
        }
        if self.lazy_budget.get() == 0 {
            self.cache.borrow_mut().insert((start, end), None);
            return None;
        }
        self.lazy_budget.set(self.lazy_budget.get() - 1);
        let fetched = self.fetch_spans(&[(start, end)]);
        let result = fetched.get(&(start, end)).and_then(|entry| entry.clone());
        self.cache.borrow_mut().insert((start, end), result.clone());
        result
    }

    /// Drop all cached results and pending registrations (e.g. when re-lowering after a source edit).
    pub fn clear(&self) {
        self.cache.borrow_mut().clear();
        self.pending.borrow_mut().clear();
        self.pending_seen.borrow_mut().clear();
    }

    /// Chunked batch fetch with an alignment guard: `TsrsProject::types_at_spans` flattens away missing
    /// responses internally, so a short result array would silently shift results onto the wrong spans. When
    /// a chunk comes back short (or fails outright), that chunk is re-queried one span at a time via
    /// `type_at_span`, which is index-aligned by construction.
    fn fetch_spans(&self, spans: &[(u32, u32)]) -> HashMap<(u32, u32), Option<TypeIR>> {
        let mut out = HashMap::with_capacity(spans.len());
        for chunk in spans.chunks(SPAN_BATCH_CHUNK) {
            match self.project.types_at_spans(&self.file, chunk) {
                Ok(matches) if matches.len() == chunk.len() => {
                    for (&span, m) in chunk.iter().zip(&matches) {
                        out.insert(span, self.convert_match(m));
                    }
                }
                Ok(_) | Err(_) => {
                    for &span in chunk {
                        match self.project.type_at_span_with_budget(&self.file, span.0, span.1, 80, 3) {
                            Ok(m) => {
                                out.insert(span, self.convert_match(&m));
                            }
                            Err(_) => {
                                self.query_errors.set(self.query_errors.get() + 1);
                                out.insert(span, None);
                            }
                        }
                    }
                }
            }
        }
        out
    }

    /// Convert one span query result into a cached-ready `TypeIR`, applying the strict fallback policy:
    /// non-exact node matches, unusable kinds, and degenerate conversions all yield `None`.
    fn convert_match(&self, m: &NodeTypeMatch) -> Option<TypeIR> {
        if !m.exact_span_match {
            return None;
        }
        let ty = &m.ty;
        if !kind_is_usable(ty.kind) {
            return None;
        }
        if let Some(ir) = runtime_type_override(ty) {
            return Some(ir);
        }
        let ir = self.project.to_type_ir(ty);
        if matches!(ir, TypeIR::Any | TypeIR::JsonValue) {
            return None;
        }
        Some(ir)
    }

    // -- AST pre-collection walker ---------------------------------------------------------------

    fn register_span_of(&self, span: oxc_span::Span) {
        self.register_span(span.start, span.end);
    }

    fn register_stmts(&self, stmts: &[Statement<'_>]) {
        for stmt in stmts {
            self.register_stmt(stmt);
        }
    }

    fn register_stmt(&self, stmt: &Statement<'_>) {
        match stmt {
            Statement::BlockStatement(block) => self.register_stmts(&block.body),
            Statement::ExpressionStatement(stmt) => self.register_expr(&stmt.expression),
            Statement::ReturnStatement(stmt) => {
                if let Some(argument) = &stmt.argument {
                    self.register_expr(argument);
                }
            }
            Statement::ThrowStatement(stmt) => self.register_expr(&stmt.argument),
            Statement::IfStatement(stmt) => {
                self.register_expr(&stmt.test);
                self.register_stmt(&stmt.consequent);
                if let Some(alternate) = &stmt.alternate {
                    self.register_stmt(alternate);
                }
            }
            Statement::WhileStatement(stmt) => {
                self.register_expr(&stmt.test);
                self.register_stmt(&stmt.body);
            }
            Statement::DoWhileStatement(stmt) => {
                self.register_stmt(&stmt.body);
                self.register_expr(&stmt.test);
            }
            Statement::LabeledStatement(stmt) => self.register_stmt(&stmt.body),
            Statement::SwitchStatement(stmt) => {
                self.register_expr(&stmt.discriminant);
                for case in &stmt.cases {
                    if let Some(test) = &case.test {
                        self.register_expr(test);
                    }
                    self.register_stmts(&case.consequent);
                }
            }
            Statement::TryStatement(stmt) => {
                self.register_stmts(&stmt.block.body);
                if let Some(handler) = &stmt.handler {
                    if let Some(param) = &handler.param {
                        self.register_binding_pattern(&param.pattern);
                    }
                    self.register_stmts(&handler.body.body);
                }
                if let Some(finalizer) = &stmt.finalizer {
                    self.register_stmts(&finalizer.body);
                }
            }
            Statement::ForStatement(stmt) => {
                if let Some(init) = &stmt.init {
                    self.register_for_init(init);
                }
                if let Some(test) = &stmt.test {
                    self.register_expr(test);
                }
                if let Some(update) = &stmt.update {
                    self.register_expr(update);
                }
                self.register_stmt(&stmt.body);
            }
            Statement::ForInStatement(stmt) => {
                self.register_for_left(&stmt.left);
                self.register_expr(&stmt.right);
                self.register_stmt(&stmt.body);
            }
            Statement::ForOfStatement(stmt) => {
                self.register_for_left(&stmt.left);
                self.register_expr(&stmt.right);
                self.register_stmt(&stmt.body);
            }
            Statement::VariableDeclaration(decl) => self.register_var_declarations(decl),
            Statement::FunctionDeclaration(func) => {
                self.register_span_of(func.span());
                self.register_formal_params(&func.params);
                if let Some(body) = &func.body {
                    self.register_stmts(&body.statements);
                }
            }
            Statement::ClassDeclaration(class) => {
                // Instance type resolves via the class symbol name; members are skipped (rarely queried).
                self.register_span_of(class.span());
            }
            Statement::ExportNamedDeclaration(export) => {
                if let Some(declaration) = &export.declaration {
                    self.register_declaration(declaration);
                }
            }
            Statement::ExportDefaultDeclaration(export) => {
                use oxc_ast::ast::ExportDefaultDeclarationKind;
                match &export.declaration {
                    ExportDefaultDeclarationKind::FunctionDeclaration(func) => {
                        self.register_formal_params(&func.params);
                        if let Some(body) = &func.body {
                            self.register_stmts(&body.statements);
                        }
                    }
                    ExportDefaultDeclarationKind::ClassDeclaration(class) => {
                        self.register_span_of(class.span());
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }

    fn register_declaration(&self, declaration: &oxc_ast::ast::Declaration<'_>) {
        use oxc_ast::ast::Declaration;
        match declaration {
            Declaration::VariableDeclaration(decl) => self.register_var_declarations(decl),
            Declaration::FunctionDeclaration(func) => {
                self.register_formal_params(&func.params);
                if let Some(body) = &func.body {
                    self.register_stmts(&body.statements);
                }
            }
            Declaration::ClassDeclaration(class) => {
                self.register_span_of(class.span());
            }
            _ => {}
        }
    }

    fn register_var_declarations(&self, decl: &VariableDeclaration<'_>) {
        for declarator in &decl.declarations {
            self.register_binding_pattern(&declarator.id);
            if let Some(init) = &declarator.init {
                self.register_expr(init);
            }
        }
    }

    fn register_for_init(&self, init: &oxc_ast::ast::ForStatementInit<'_>) {
        use oxc_ast::ast::ForStatementInit;
        match init {
            ForStatementInit::VariableDeclaration(decl) => self.register_var_declarations(decl),
            _ => {
                if let Some(expr) = init.as_expression() {
                    self.register_expr(expr);
                }
            }
        }
    }

    fn register_for_left(&self, left: &oxc_ast::ast::ForStatementLeft<'_>) {
        use oxc_ast::ast::ForStatementLeft;
        match left {
            ForStatementLeft::VariableDeclaration(decl) => self.register_var_declarations(decl),
            _ => {
                if let Some(target) = left.as_assignment_target() {
                    self.register_assignment_target(target);
                }
            }
        }
    }

    fn register_formal_params(&self, params: &FormalParameters<'_>) {
        for param in &params.items {
            self.register_binding_pattern(&param.pattern);
        }
        if let Some(rest) = &params.rest {
            self.register_binding_pattern(&rest.argument);
        }
    }

    fn register_binding_pattern(&self, pattern: &BindingPattern<'_>) {
        match &pattern.kind {
            BindingPatternKind::BindingIdentifier(id) => self.register_span_of(id.span()),
            BindingPatternKind::AssignmentPattern(assign) => {
                self.register_binding_pattern(&assign.left);
                self.register_expr(&assign.right);
            }
            BindingPatternKind::ObjectPattern(object) => {
                for property in &object.properties {
                    self.register_binding_pattern(&property.value);
                }
                if let Some(rest) = &object.rest {
                    self.register_binding_pattern(&rest.argument);
                }
            }
            BindingPatternKind::ArrayPattern(array) => {
                for element in array.elements.iter().flatten() {
                    self.register_binding_pattern(element);
                }
                if let Some(rest) = &array.rest {
                    self.register_binding_pattern(&rest.argument);
                }
            }
        }
    }

    fn register_argument(&self, argument: &Argument<'_>) {
        match argument {
            Argument::SpreadElement(spread) => self.register_expr(&spread.argument),
            _ => {
                if let Some(expr) = argument.as_expression() {
                    self.register_expr(expr);
                }
            }
        }
    }

    fn register_assignment_target(&self, target: &oxc_ast::ast::AssignmentTarget<'_>) {
        use oxc_ast::ast::AssignmentTarget;
        match target {
            AssignmentTarget::AssignmentTargetIdentifier(id) => self.register_span_of(id.span()),
            AssignmentTarget::StaticMemberExpression(m) => {
                self.register_span_of(m.span());
                self.register_expr(&m.object);
            }
            AssignmentTarget::ComputedMemberExpression(m) => {
                self.register_span_of(m.span());
                self.register_expr(&m.object);
                self.register_expr(&m.expression);
            }
            AssignmentTarget::PrivateFieldExpression(m) => {
                self.register_span_of(m.span());
                self.register_expr(&m.object);
            }
            // Array/object assignment targets (`[a, b] = ...`) and TS-wrapped targets: skipped.
            _ => {}
        }
    }

    fn register_chain_element(&self, element: &ChainElement<'_>) {
        match element {
            ChainElement::StaticMemberExpression(m) => {
                self.register_span_of(m.span());
                self.register_expr(&m.object);
            }
            ChainElement::ComputedMemberExpression(m) => {
                self.register_span_of(m.span());
                self.register_expr(&m.object);
                self.register_expr(&m.expression);
            }
            ChainElement::CallExpression(call) => {
                self.register_span_of(call.span());
                self.register_expr(&call.callee);
                for argument in &call.arguments {
                    self.register_argument(argument);
                }
            }
            ChainElement::TSNonNullExpression(inner) => self.register_expr(&inner.expression),
            ChainElement::PrivateFieldExpression(_) => {}
        }
    }

    fn register_expr(&self, expr: &Expression<'_>) {
        match expr {
            Expression::Identifier(id) => self.register_span_of(id.span()),
            Expression::StaticMemberExpression(m) => {
                self.register_span_of(m.span());
                self.register_expr(&m.object);
            }
            Expression::ComputedMemberExpression(m) => {
                self.register_span_of(m.span());
                self.register_expr(&m.object);
                self.register_expr(&m.expression);
            }
            Expression::CallExpression(call) => {
                self.register_span_of(call.span());
                self.register_expr(&call.callee);
                for argument in &call.arguments {
                    self.register_argument(argument);
                }
            }
            Expression::NewExpression(new_expr) => {
                self.register_span_of(new_expr.span());
                self.register_expr(&new_expr.callee);
                for argument in &new_expr.arguments {
                    self.register_argument(argument);
                }
            }
            Expression::ChainExpression(chain) => self.register_chain_element(&chain.expression),
            Expression::ArrowFunctionExpression(arrow) => {
                self.register_span_of(arrow.span());
                self.register_formal_params(&arrow.params);
                self.register_stmts(&arrow.body.statements);
            }
            Expression::FunctionExpression(func) => {
                self.register_span_of(func.span());
                self.register_formal_params(&func.params);
                if let Some(body) = &func.body {
                    self.register_stmts(&body.statements);
                }
            }
            Expression::ClassExpression(class) => self.register_span_of(class.span()),
            Expression::ConditionalExpression(cond) => {
                self.register_expr(&cond.test);
                self.register_expr(&cond.consequent);
                self.register_expr(&cond.alternate);
            }
            Expression::BinaryExpression(bin) => {
                self.register_expr(&bin.left);
                self.register_expr(&bin.right);
            }
            Expression::LogicalExpression(logical) => {
                self.register_expr(&logical.left);
                self.register_expr(&logical.right);
            }
            Expression::AssignmentExpression(assign) => {
                self.register_assignment_target(&assign.left);
                self.register_expr(&assign.right);
            }
            Expression::UnaryExpression(unary) => self.register_expr(&unary.argument),
            Expression::UpdateExpression(update) => match &update.argument {
                // `argument` is a simple assignment target, not a full expression.
                SimpleAssignmentTarget::AssignmentTargetIdentifier(id) => {
                    self.register_span_of(id.span())
                }
                SimpleAssignmentTarget::StaticMemberExpression(m) => {
                    self.register_span_of(m.span());
                    self.register_expr(&m.object);
                }
                SimpleAssignmentTarget::ComputedMemberExpression(m) => {
                    self.register_span_of(m.span());
                    self.register_expr(&m.object);
                    self.register_expr(&m.expression);
                }
                _ => {}
            },
            Expression::AwaitExpression(await_expr) => self.register_expr(&await_expr.argument),
            Expression::YieldExpression(yield_expr) => {
                if let Some(argument) = &yield_expr.argument {
                    self.register_expr(argument);
                }
            }
            Expression::SequenceExpression(sequence) => {
                for expr in &sequence.expressions {
                    self.register_expr(expr);
                }
            }
            Expression::ParenthesizedExpression(paren) => self.register_expr(&paren.expression),
            Expression::TSAsExpression(ts) => self.register_expr(&ts.expression),
            Expression::TSSatisfiesExpression(ts) => self.register_expr(&ts.expression),
            Expression::TSNonNullExpression(ts) => self.register_expr(&ts.expression),
            Expression::TSTypeAssertion(ts) => self.register_expr(&ts.expression),
            Expression::TSInstantiationExpression(ts) => self.register_expr(&ts.expression),
            Expression::ArrayExpression(array) => {
                for element in &array.elements {
                    match element {
                        ArrayExpressionElement::SpreadElement(spread) => {
                            self.register_expr(&spread.argument)
                        }
                        ArrayExpressionElement::Elision(_) => {}
                        _ => {
                            if let Some(inner) = element.as_expression() {
                                self.register_expr(inner);
                            }
                        }
                    }
                }
            }
            Expression::ObjectExpression(object) => {
                for property in &object.properties {
                    match property {
                        ObjectPropertyKind::ObjectProperty(prop) => {
                            if prop.computed {
                                // Computed keys may hold arbitrary expressions; values always do.
                                if let Some(key) = prop.key.as_expression() {
                                    self.register_expr(key);
                                }
                            }
                            self.register_expr(&prop.value);
                        }
                        ObjectPropertyKind::SpreadProperty(spread) => {
                            self.register_expr(&spread.argument)
                        }
                    }
                }
            }
            Expression::TemplateLiteral(template) => {
                self.register_span_of(template.span());
                for expr in &template.expressions {
                    self.register_expr(expr);
                }
            }
            Expression::TaggedTemplateExpression(tagged) => {
                self.register_span_of(tagged.span());
                self.register_expr(&tagged.tag);
            }
            // Literals (`string`/`number`/`bool`/`null`/`bigint`/regex), `this`, `super`, meta-property and
            // dynamic `import()` carry no interesting resolver queries: legacy inference covers literals and
            // skipping them keeps batches small.
            _ => {}
        }
    }
}

/// Kinds whose structural conversion would produce `TypeIR::Any` (or which represent unresolved generics /
/// erased positions where the legacy heuristic is at least as good): treat as "no tsrs type" and fall back.
fn kind_is_usable(kind: TypeKind) -> bool {
    !matches!(
        kind,
        TypeKind::Any
            | TypeKind::Unknown
            | TypeKind::Never
            | TypeKind::Symbol
            | TypeKind::TypeParameter
            | TypeKind::Other
    )
}

/// Runtime-shim override table applied *before* structural `ResolvedType -> TypeIR` conversion, for
/// standard-library interfaces whose structural shape would otherwise expand into giant method
/// `InlineStruct`s (or be blocked into `Any` by `rusty_tsrs::is_user_named_reference`).
///
/// Every emitted name is one `rusty-codegen`'s `type_ir_to_rust_impl` already recognizes:
/// - `Date` → `JsDate` (shim; `infer_type_from_expr` uses the same name for `new Date()`)
/// - `RegExp` → `JsRegExp`, `Error` → `JsError`
/// - bare `Map`/`ReadonlyMap`/`WeakMap` → `Named("Map")` → `HashMap<String, serde_json::Value>` (the exact
///   codegen mapping for bare collection types; generic `Map<K, V>` arguments are not exposed on
///   `ResolvedType`, so the value type cannot be recovered here)
/// - bare `Set`/`ReadonlySet`/`WeakSet` → `JsSet` → `JsSet<serde_json::Value>`
/// - `Promise` → `Named("Promise")` → `JsPromiseStub`, which `emit_expr` treats as an already-resolved
///   JS promise value (distinct from Rust `async fn` futures)
///
/// DOM/React/three names (`HTMLDivElement`, `KeyboardEvent`, `MouseEvent`, ...) intentionally fall through:
/// they are not blocklisted in `rusty_tsrs`, so `to_type_ir` emits `Named(<symbol>)` and the codegen table
/// maps them exactly like `lower_types::lower_ts_type` conventions do. Known gap: overrides apply only at
/// the top level of a resolved type — a stdlib interface nested inside an array/union/field still lowers
/// structurally (future work: an override hook inside `rusty_tsrs::ResolvedType::to_type_ir_resolving`).
fn runtime_type_override(ty: &ResolvedType) -> Option<TypeIR> {
    if ty.kind != TypeKind::Object {
        return None;
    }
    let name = ty.symbol_name.as_deref()?;
    match name {
        "Date" => Some(TypeIR::Named("JsDate".to_string())),
        "RegExp" => Some(TypeIR::Named("JsRegExp".to_string())),
        "Error" => Some(TypeIR::Named("JsError".to_string())),
        "Map" | "ReadonlyMap" | "WeakMap" => Some(TypeIR::Named("Map".to_string())),
        "Set" | "ReadonlySet" | "WeakSet" => Some(TypeIR::Named("JsSet".to_string())),
        "Promise" => Some(TypeIR::Named("Promise".to_string())),
        _ => None,
    }
}

/// Populate the project-wide canonical named-type registry exactly once per snapshot (see
/// [`INDEXED_SNAPSHOTS`]). Holds the global lock while indexing so concurrent contexts observe either a
/// fully-indexed project or skip entirely — never a half-built registry mid-lowering.
fn ensure_named_type_index(project: &TsrsProject) {
    let registry = indexed_snapshots();
    let mut guard = registry.lock().unwrap_or_else(|e| e.into_inner());
    if !guard.insert(project.snapshot_id()) {
        return;
    }
    let files: Vec<PathBuf> = project
        .source_files()
        .iter()
        .filter(|file| {
            !file.starts_with("bundled:")
                && !file.starts_with("file:")
                && !file.contains("node_modules")
                && !file.ends_with(".d.ts")
        })
        .filter(|file| {
            Path::new(file)
                .extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(|ext| matches!(ext, "ts" | "tsx" | "mts" | "cts" | "js" | "jsx" | "mjs" | "cjs"))
        })
        .map(PathBuf::from)
        .collect();
    for file in files {
        // Per-file isolation: one unreadable/odd file must not abort indexing for the rest.
        let _ = project.index_named_types_in_files([file.as_path()]);
    }
}


fn default_lazy_budget() -> usize {
    std::env::var("RUSTY_TSRS_LAZY_LIMIT")
        .ok()
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or(120)
}

/// Conservative conversion from a cheap `TypeSummary` into `TypeIR`. Returns `None` when a full
/// structural lookup is needed to know exact fields/callback signatures.
fn summary_to_type_ir(sum: &TypeSummary) -> Option<TypeIR> {
    match sum.kind {
        TypeKind::Number | TypeKind::NumberLiteral => return Some(TypeIR::Number),
        TypeKind::String | TypeKind::StringLiteral => return Some(TypeIR::String),
        TypeKind::Boolean | TypeKind::BooleanLiteral => return Some(TypeIR::Bool),
        TypeKind::Void => return Some(TypeIR::Void),
        TypeKind::Null | TypeKind::Undefined | TypeKind::Any | TypeKind::Unknown => return None,
        _ => {}
    }
    // Runtime-shimmed stdlib classes named in summary.
    if let Some(sym) = sum.symbol_name.as_deref() {
        match sym {
            "Date" => return Some(TypeIR::Named("JsDate".to_string())),
            "RegExp" => return Some(TypeIR::Named("JsRegExp".to_string())),
            _ => {}
        }
        if sym.starts_with("Zod") || sym == "__function" || sym == "__object" {
            return None;
        }
    }
    if sum.kind == TypeKind::Array {
        if let Some(elem) = sum.text.strip_suffix("[]") {
            return simple_named_or_prim(elem.trim()).map(|t| TypeIR::Array(Box::new(t)));
        }
        if let Some(inner) = sum.text.strip_prefix("Array<").and_then(|s| s.strip_suffix('>')) {
            return simple_named_or_prim(inner.trim()).map(|t| TypeIR::Array(Box::new(t)));
        }
        return None;
    }
    if sum.kind == TypeKind::Union {
        let parts: Vec<&str> = sum.text.split('|').map(str::trim).filter(|s| !s.is_empty()).collect();
        if parts.len() >= 2 && parts.len() <= 16 {
            let non_null: Vec<&&str> = parts.iter().filter(|p| !matches!(**p, "undefined" | "null")).collect();
            if non_null.len() + 1 == parts.len() {
                if non_null.len() == 1
                    && let Some(inner) = simple_named_or_prim(non_null[0])
                {
                    return Some(TypeIR::Option(Box::new(inner)));
                }
            } else if non_null.len() == parts.len()
                && parts.iter().all(|p| p.starts_with('"') || p.starts_with('\''))
            {
                return Some(TypeIR::String);
            }
        }
        return None;
    }
    if let Some(alias) = sum.alias_name.as_deref()
        && is_user_named_reference(alias)
        && !alias.starts_with("Zod")
        && !alias.starts_with("Promise")
    {
        return Some(TypeIR::Named(alias.to_string()));
    }
    None
}

fn simple_named_or_prim(s: &str) -> Option<TypeIR> {
    match s {
        "number" => Some(TypeIR::Number),
        "string" => Some(TypeIR::String),
        "boolean" => Some(TypeIR::Bool),
        _ if is_user_named_reference(s) && !s.starts_with("Zod") => Some(TypeIR::Named(s.to_string())),
        _ => None,
    }
}

/// Whether a tsrs-derived `TypeIR` is concrete enough to replace a missing/inferred `Any` fallback.
pub fn is_concrete_tsrs_type(t: &TypeIR) -> bool {
    match t {
        TypeIR::Any | TypeIR::JsonValue | TypeIR::Void => false,
        TypeIR::Option(inner) => is_concrete_tsrs_type(inner),
        _ => true,
    }
}
