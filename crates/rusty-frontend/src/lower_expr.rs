use std::collections::HashMap;

use oxc_ast::ast::{
    Argument, ArrayExpressionElement, AssignmentOperator, AssignmentTarget, BinaryOperator,
    BindingPattern, BindingPatternKind, CallExpression, ChainElement, Expression, ForStatementInit,
    ForStatementLeft, LogicalOperator, ObjectPropertyKind, SimpleAssignmentTarget, Statement,
    UnaryOperator, UpdateOperator, VariableDeclarationKind,
};
use oxc_span::GetSpan;
use rusty_ir::{
    ArrowBody, AssignOp, BinaryOp, Diagnostic, ExprIR, ObjectFieldIR, OptionalChainOp, ParamIR,
    SpreadItem, StmtIR, SwitchCaseIR, TemplatePart, TypeIR, UnaryOp, UpdateOp,
};

use crate::lower_types::{
    binding_ident_name, binding_pattern_type, collect_ts_type_params, erase_type_params,
    erase_type_params_in_expr, erase_type_params_in_stmts, is_ts_const_type, lower_ts_type,
    property_key_name, rest_param_type, wrap_uninitialized_type,
};
use crate::parser::SourceFile;

/// Context for lowering expressions and statements within a single source file.
pub struct ExprLowerer<'a, 'b> {
    pub source_file: &'a SourceFile<'a>,
    pub diagnostics: &'b mut Vec<Diagnostic>,
    shader_imports: Option<&'b HashMap<String, String>>,
    css_modules: Option<&'b HashMap<String, HashMap<String, String>>>,
    asset_imports: Option<&'b HashMap<String, String>>,
    tsrs_expr: Option<&'b crate::tsrs_expr::TsrsExprContext>,
    keydown_param: Option<String>,
    destruct_counter: usize,
}

impl<'a, 'b> ExprLowerer<'a, 'b> {
    pub fn new(source_file: &'a SourceFile<'a>, diagnostics: &'b mut Vec<Diagnostic>) -> Self {
        Self {
            source_file,
            diagnostics,
            shader_imports: None,
            css_modules: None,
            asset_imports: None,
            tsrs_expr: None,
            keydown_param: None,
            destruct_counter: 0,
        }
    }

    /// Attach imported WGSL shader identifier mappings (`local_ident -> SHADER_CONST`).
    pub fn with_shader_imports(mut self, imports: &'b HashMap<String, String>) -> Self {
        self.shader_imports = Some(imports);
        self
    }

    /// Attach imported CSS Module bindings (`local_ident -> { class_name -> scoped_class }`).
    pub fn with_css_modules(
        mut self,
        modules: &'b HashMap<String, HashMap<String, String>>,
    ) -> Self {
        self.css_modules = Some(modules);
        self
    }

    /// Attach tsrs-resolved per-file type context for unannotated params/locals.
    pub fn with_tsrs_expr(mut self, tsrs: Option<&'b crate::tsrs_expr::TsrsExprContext>) -> Self {
        self.tsrs_expr = tsrs;
        self
    }

    /// Query tsrs for an exact AST span type when cached/pre-batched or within lazy budget.
    pub fn tsrs_type_at(&self, start: u32, end: u32) -> Option<TypeIR> {
        self.tsrs_expr
            .and_then(|ctx| ctx.expr_type_ir(start, end))
            .filter(crate::tsrs_expr::is_concrete_tsrs_type)
    }

    /// Attach imported static asset identifier mappings (`local_ident -> "assets/<file>"`).
    pub fn with_asset_imports(mut self, imports: &'b HashMap<String, String>) -> Self {
        self.asset_imports = Some(imports);
        self
    }

    /// Recognize `<param>.key` as `ExprIR::EventKey` while lowering a keyboard/event handler.
    pub fn with_keydown_param(mut self, param: Option<String>) -> Self {
        self.keydown_param = param;
        self
    }

    /// Lower a sequence of statements, inlining calls to local inner functions declared in this block.
    pub fn lower_stmts(&mut self, stmts: &[Statement<'a>]) -> Vec<StmtIR> {
        let mut local_fns: HashMap<String, Vec<StmtIR>> = HashMap::new();
        let mut out = Vec::new();
        for stmt in stmts {
            self.lower_stmt_into(stmt, &mut local_fns, &mut out);
        }
        out
    }

    fn lower_stmt_into(
        &mut self,
        stmt: &Statement<'a>,
        local_fns: &mut HashMap<String, Vec<StmtIR>>,
        out: &mut Vec<StmtIR>,
    ) {
        match stmt {
            Statement::BlockStatement(block) => {
                let mut inner_fns = local_fns.clone();
                for s in &block.body {
                    self.lower_stmt_into(s, &mut inner_fns, out);
                }
            }
            Statement::FunctionDeclaration(func) => {
                if let Some(id) = &func.id
                    && let Some(body) = &func.body
                {
                    let tp = collect_ts_type_params(func.type_parameters.as_deref());
                    let (mut params, mut lowered) =
                        self.lower_formal_params_desugared(&func.params);
                    let prev_keydown = if params
                        .iter()
                        .any(|p| self.keydown_param.as_deref() == Some(p.name.as_str()))
                    {
                        self.keydown_param.take()
                    } else {
                        None
                    };
                    lowered.extend(self.lower_stmts(&body.statements));
                    if prev_keydown.is_some() {
                        self.keydown_param = prev_keydown;
                    }
                    if !tp.is_empty() {
                        for p in &mut params {
                            p.ty = p.ty.take().map(|t| erase_type_params(t, &tp));
                            if let Some(default_val) = &mut p.default_value {
                                erase_type_params_in_expr(default_val, &tp);
                            }
                        }
                        erase_type_params_in_stmts(&mut lowered, &tp);
                    }
                    // Keep zero-arg void helper inlining (including async loaders inside useEffect).
                    if params.is_empty() && !stmts_contain_value_return(&lowered) {
                        local_fns.insert(id.name.to_string(), lowered);
                    } else {
                        out.push(StmtIR::Let {
                            name: id.name.to_string(),
                            ty: None,
                            init: ExprIR::ArrowFn {
                                params,
                                body: ArrowBody::Block(lowered),
                                is_async: func.r#async,
                            },
                            mutable: false,
                        });
                    }
                }
            }
            Statement::VariableDeclaration(decl) => {
                let mutable = matches!(
                    decl.kind,
                    VariableDeclarationKind::Let | VariableDeclarationKind::Var
                );
                for declarator in &decl.declarations {
                    self.lower_var_declarator(
                        &declarator.id,
                        declarator.init.as_ref(),
                        mutable,
                        out,
                    );
                }
            }
            Statement::ExpressionStatement(expr_stmt) => {
                if is_prevent_default_call(&expr_stmt.expression) {
                    out.push(StmtIR::PreventDefault);
                    return;
                }
                if is_stop_propagation_call(&expr_stmt.expression) {
                    out.push(StmtIR::Expr(ExprIR::StopPropagation));
                    return;
                }
                if let Some(callee_name) = extract_local_void_or_plain_call(&expr_stmt.expression)
                    && let Some(inlined) = local_fns.get(&callee_name)
                {
                    out.extend(inlined.clone());
                    return;
                }
                match unwrap_expr(&expr_stmt.expression) {
                    Expression::AssignmentExpression(assign) => {
                        let op = lower_assign_op(assign.operator);
                        let target = self.lower_assignment_target(&assign.left);
                        let value = self.lower_expr(&assign.right);
                        out.push(StmtIR::Assign { target, op, value });
                    }
                    Expression::UpdateExpression(update) => {
                        let target = self.lower_simple_assignment_target(&update.argument);
                        let op = match update.operator {
                            UpdateOperator::Increment => AssignOp::AddAssign,
                            UpdateOperator::Decrement => AssignOp::SubAssign,
                        };
                        out.push(StmtIR::Assign {
                            target,
                            op,
                            value: ExprIR::NumberLit(1.0),
                        });
                    }
                    other => {
                        let lowered = self.lower_expr(other);
                        out.push(StmtIR::Expr(lowered));
                    }
                }
            }
            Statement::IfStatement(if_stmt) => {
                let test = self.lower_expr(&if_stmt.test);
                let consequent = self.lower_single_or_block(&if_stmt.consequent, local_fns);
                let alternate = if_stmt
                    .alternate
                    .as_ref()
                    .map(|alt| self.lower_single_or_block(alt, local_fns));
                out.push(StmtIR::If {
                    test,
                    consequent,
                    alternate,
                });
            }
            Statement::WhileStatement(while_stmt) => {
                let test = self.lower_expr(&while_stmt.test);
                let body = self.lower_single_or_block(&while_stmt.body, local_fns);
                out.push(StmtIR::While { test, body });
            }
            Statement::DoWhileStatement(do_stmt) => {
                let body = self.lower_single_or_block(&do_stmt.body, local_fns);
                let test = self.lower_expr(&do_stmt.test);
                out.extend(body.clone());
                out.push(StmtIR::While { test, body });
            }
            Statement::ForStatement(for_stmt) => {
                let mut init = None;
                if let Some(raw_init) = &for_stmt.init {
                    match raw_init {
                        ForStatementInit::VariableDeclaration(decl) => {
                            let mutable = matches!(
                                decl.kind,
                                VariableDeclarationKind::Let | VariableDeclarationKind::Var
                            );
                            let mut stmts = Vec::new();
                            for d in &decl.declarations {
                                self.lower_var_declarator(
                                    &d.id,
                                    d.init.as_ref(),
                                    mutable,
                                    &mut stmts,
                                );
                            }
                            if stmts.len() > 1 {
                                let last = stmts.pop();
                                out.extend(stmts);
                                init = last.map(Box::new);
                            } else {
                                init = stmts.into_iter().next().map(Box::new);
                            }
                        }
                        other => {
                            init = other
                                .as_expression()
                                .map(|e| Box::new(StmtIR::Expr(self.lower_expr(e))));
                        }
                    }
                }
                let test = for_stmt.test.as_ref().map(|e| self.lower_expr(e));
                let update = for_stmt.update.as_ref().map(|e| match unwrap_expr(e) {
                    Expression::AssignmentExpression(assign) => Box::new(StmtIR::Assign {
                        target: self.lower_assignment_target(&assign.left),
                        op: lower_assign_op(assign.operator),
                        value: self.lower_expr(&assign.right),
                    }),
                    Expression::UpdateExpression(up) => Box::new(StmtIR::Assign {
                        target: self.lower_simple_assignment_target(&up.argument),
                        op: match up.operator {
                            UpdateOperator::Increment => AssignOp::AddAssign,
                            UpdateOperator::Decrement => AssignOp::SubAssign,
                        },
                        value: ExprIR::NumberLit(1.0),
                    }),
                    other => Box::new(StmtIR::Expr(self.lower_expr(other))),
                });
                let body = self.lower_single_or_block(&for_stmt.body, local_fns);
                out.push(StmtIR::For {
                    init,
                    test,
                    update,
                    body,
                });
            }
            Statement::ForOfStatement(for_of) => {
                let mut prefix_stmts = Vec::new();
                let binding = match &for_of.left {
                    ForStatementLeft::VariableDeclaration(decl) => {
                        if let Some(d) = decl.declarations.first() {
                            if let Some(ident) = binding_ident_name(&d.id) {
                                ident
                            } else {
                                let tmp = format!("__for_of_{}", self.destruct_counter);
                                self.destruct_counter += 1;
                                let mutable = matches!(
                                    decl.kind,
                                    VariableDeclarationKind::Let | VariableDeclarationKind::Var
                                );
                                self.desugar_binding_pattern(
                                    &d.id,
                                    &ExprIR::Ident(tmp.clone()),
                                    mutable,
                                    &mut prefix_stmts,
                                );
                                tmp
                            }
                        } else {
                            "item".to_string()
                        }
                    }
                    other => other
                        .as_assignment_target()
                        .and_then(|t| match t {
                            AssignmentTarget::AssignmentTargetIdentifier(id) => {
                                Some(id.name.to_string())
                            }
                            _ => None,
                        })
                        .unwrap_or_else(|| "item".to_string()),
                };
                let iterable = self.lower_expr(&for_of.right);
                let mut body = prefix_stmts;
                body.extend(self.lower_single_or_block(&for_of.body, local_fns));
                out.push(StmtIR::ForOf {
                    binding,
                    iterable,
                    body,
                });
            }
            Statement::SwitchStatement(switch_stmt) => {
                let discriminant = self.lower_expr(&switch_stmt.discriminant);
                let mut cases = Vec::new();
                for case in &switch_stmt.cases {
                    let test = case.test.as_ref().map(|e| self.lower_expr(e));
                    let mut body = Vec::new();
                    let mut case_fns = local_fns.clone();
                    for s in &case.consequent {
                        self.lower_stmt_into(s, &mut case_fns, &mut body);
                    }
                    cases.push(SwitchCaseIR { test, body });
                }
                out.push(StmtIR::Switch {
                    discriminant,
                    cases,
                });
            }
            Statement::BreakStatement(_) => out.push(StmtIR::Break),
            Statement::ContinueStatement(_) => out.push(StmtIR::Continue),
            Statement::TryStatement(try_stmt) => {
                let try_body = self.lower_stmts(&try_stmt.block.body);
                let (catch_param, catch_body) = match &try_stmt.handler {
                    Some(handler) => {
                        let param = handler
                            .param
                            .as_ref()
                            .and_then(|p| binding_ident_name(&p.pattern));
                        let body = self.lower_stmts(&handler.body.body);
                        (param, body)
                    }
                    None => (None, Vec::new()),
                };
                let finally_body = try_stmt
                    .finalizer
                    .as_ref()
                    .map(|f| self.lower_stmts(&f.body))
                    .unwrap_or_default();
                out.push(StmtIR::TryCatch {
                    try_body,
                    catch_param,
                    catch_body,
                    finally_body,
                });
            }
            Statement::ReturnStatement(ret) => {
                let value = ret.argument.as_ref().map(|arg| self.lower_expr(arg));
                out.push(StmtIR::Return(value));
            }
            Statement::ThrowStatement(throw_stmt) => {
                let arg = unwrap_expr(&throw_stmt.argument);
                let lowered = if let Expression::NewExpression(new_expr) = arg
                    && let Expression::Identifier(id) = unwrap_expr(&new_expr.callee)
                    && id.name == "Error"
                {
                    new_expr
                        .arguments
                        .first()
                        .and_then(|a| a.as_expression())
                        .map(|e| self.lower_expr(e))
                        .unwrap_or_else(|| ExprIR::StringLit("Error".to_string()))
                } else {
                    self.lower_expr(arg)
                };
                out.push(StmtIR::Throw(lowered));
            }
            Statement::EmptyStatement(_) => {}
            other => {
                let source = self.source_file.slice_span(other.span()).to_string();
                if !source.trim().is_empty() {
                    out.push(StmtIR::Expr(ExprIR::Unsupported {
                        source,
                        reason: "unsupported statement".to_string(),
                    }));
                }
            }
        }
    }

    fn lower_single_or_block(
        &mut self,
        stmt: &Statement<'a>,
        local_fns: &mut HashMap<String, Vec<StmtIR>>,
    ) -> Vec<StmtIR> {
        let mut inner = Vec::new();
        self.lower_stmt_into(stmt, local_fns, &mut inner);
        inner
    }

    pub(crate) fn lower_var_declarator(
        &mut self,
        pattern: &BindingPattern<'a>,
        init_opt: Option<&Expression<'a>>,
        mutable: bool,
        out: &mut Vec<StmtIR>,
    ) {
        if let Some(name) = binding_ident_name(pattern) {
            let mut ty = binding_pattern_type(pattern);
            let type_hint = ty.as_ref().and_then(named_type_hint);

            let init = match init_opt {
                Some(expr) => {
                    if ty.is_none()
                        && let Some(asserted_ty) = extract_as_assertion_type(expr)
                    {
                        ty = Some(asserted_ty);
                    }
                    if ty.as_ref().is_none_or(|t| !crate::tsrs_expr::is_concrete_tsrs_type(t))
                        && let Some(t) = self.tsrs_type_at(expr.span().start, expr.span().end)
                    {
                        ty = Some(t);
                    }
                    self.lower_expr_with_hint(expr, type_hint.as_deref())
                }
                None => {
                    ty = Some(wrap_uninitialized_type(ty));
                    ExprIR::NullLit
                }
            };

            out.push(StmtIR::Let {
                name,
                ty,
                init,
                mutable,
            });
            return;
        }

        let Some(init_expr) = init_opt else {
            return;
        };
        let lowered_init = self.lower_expr(init_expr);
        let source_expr = if matches!(lowered_init, ExprIR::Ident(_)) {
            lowered_init
        } else {
            let temp = format!("__destruct_{}", self.destruct_counter);
            self.destruct_counter += 1;
            out.push(StmtIR::Let {
                name: temp.clone(),
                ty: binding_pattern_type(pattern),
                init: lowered_init,
                mutable: false,
            });
            ExprIR::Ident(temp)
        };
        self.desugar_binding_pattern(pattern, &source_expr, mutable, out);
    }

    fn desugar_binding_pattern(
        &mut self,
        pattern: &BindingPattern<'a>,
        source: &ExprIR,
        mutable: bool,
        out: &mut Vec<StmtIR>,
    ) {
        match &pattern.kind {
            BindingPatternKind::ObjectPattern(obj) => {
                let mut excluded_keys = Vec::new();
                for prop in &obj.properties {
                    let Some(key) = property_key_name(&prop.key) else {
                        continue;
                    };
                    excluded_keys.push(SpreadItem::Item(ExprIR::StringLit(key.clone())));
                    let member_expr = ExprIR::Member {
                        object: Box::new(source.clone()),
                        property: key,
                    };
                    match &prop.value.kind {
                        BindingPatternKind::BindingIdentifier(id) => {
                            let mut ty = binding_pattern_type(&prop.value);
                            if ty.as_ref().is_none_or(|t| !crate::tsrs_expr::is_concrete_tsrs_type(t))
                                && let Some(t) = self.tsrs_type_at(id.span.start, id.span.end)
                            {
                                ty = Some(t);
                            }
                            out.push(StmtIR::Let {
                                name: id.name.to_string(),
                                ty,
                                init: member_expr,
                                mutable,
                            });
                        }
                        BindingPatternKind::AssignmentPattern(assign) => {
                            let default_val = self.lower_expr(&assign.right);
                            let coalesced = ExprIR::Binary {
                                op: BinaryOp::NullishCoalesce,
                                left: Box::new(member_expr),
                                right: Box::new(default_val),
                            };
                            if let Some(name) = binding_ident_name(&assign.left) {
                                out.push(StmtIR::Let {
                                    name,
                                    ty: binding_pattern_type(&assign.left),
                                    init: coalesced,
                                    mutable,
                                });
                            } else {
                                let temp = format!("__destruct_{}", self.destruct_counter);
                                self.destruct_counter += 1;
                                out.push(StmtIR::Let {
                                    name: temp.clone(),
                                    ty: binding_pattern_type(&assign.left),
                                    init: coalesced,
                                    mutable: false,
                                });
                                self.desugar_binding_pattern(
                                    &assign.left,
                                    &ExprIR::Ident(temp),
                                    mutable,
                                    out,
                                );
                            }
                        }
                        _ => {
                            self.desugar_binding_pattern(&prop.value, &member_expr, mutable, out);
                        }
                    }
                }
                if let Some(rest) = &obj.rest {
                    let omit_expr = ExprIR::Call {
                        callee: Box::new(ExprIR::Ident("__rusty_object_omit".to_string())),
                        args: vec![source.clone(), ExprIR::ArrayLit(excluded_keys)],
                    };
                    if let Some(name) = binding_ident_name(&rest.argument) {
                        out.push(StmtIR::Let {
                            name,
                            ty: Some(TypeIR::JsonValue),
                            init: omit_expr,
                            mutable,
                        });
                    } else {
                        let temp = format!("__destruct_{}", self.destruct_counter);
                        self.destruct_counter += 1;
                        out.push(StmtIR::Let {
                            name: temp.clone(),
                            ty: Some(TypeIR::JsonValue),
                            init: omit_expr,
                            mutable: false,
                        });
                        self.desugar_binding_pattern(
                            &rest.argument,
                            &ExprIR::Ident(temp),
                            mutable,
                            out,
                        );
                    }
                }
            }
            BindingPatternKind::ArrayPattern(arr) => {
                for (idx, elem) in arr.elements.iter().enumerate() {
                    let Some(elem_pat) = elem else {
                        continue;
                    };
                    let index_expr = ExprIR::Index {
                        object: Box::new(source.clone()),
                        index: Box::new(ExprIR::NumberLit(idx as f64)),
                    };
                    match &elem_pat.kind {
                        BindingPatternKind::BindingIdentifier(id) => {
                            out.push(StmtIR::Let {
                                name: id.name.to_string(),
                                ty: binding_pattern_type(elem_pat),
                                init: index_expr,
                                mutable,
                            });
                        }
                        BindingPatternKind::AssignmentPattern(assign) => {
                            let default_val = self.lower_expr(&assign.right);
                            let coalesced = ExprIR::Binary {
                                op: BinaryOp::NullishCoalesce,
                                left: Box::new(index_expr),
                                right: Box::new(default_val),
                            };
                            if let Some(name) = binding_ident_name(&assign.left) {
                                out.push(StmtIR::Let {
                                    name,
                                    ty: binding_pattern_type(&assign.left),
                                    init: coalesced,
                                    mutable,
                                });
                            } else {
                                let temp = format!("__destruct_{}", self.destruct_counter);
                                self.destruct_counter += 1;
                                out.push(StmtIR::Let {
                                    name: temp.clone(),
                                    ty: binding_pattern_type(&assign.left),
                                    init: coalesced,
                                    mutable: false,
                                });
                                self.desugar_binding_pattern(
                                    &assign.left,
                                    &ExprIR::Ident(temp),
                                    mutable,
                                    out,
                                );
                            }
                        }
                        _ => {
                            self.desugar_binding_pattern(elem_pat, &index_expr, mutable, out);
                        }
                    }
                }
                if let Some(rest) = &arr.rest {
                    let slice_expr = ExprIR::MethodCall {
                        receiver: Box::new(source.clone()),
                        method: "slice".to_string(),
                        args: vec![ExprIR::NumberLit(arr.elements.len() as f64)],
                    };
                    if let Some(name) = binding_ident_name(&rest.argument) {
                        out.push(StmtIR::Let {
                            name,
                            ty: None,
                            init: slice_expr,
                            mutable,
                        });
                    } else {
                        let temp = format!("__destruct_{}", self.destruct_counter);
                        self.destruct_counter += 1;
                        out.push(StmtIR::Let {
                            name: temp.clone(),
                            ty: None,
                            init: slice_expr,
                            mutable: false,
                        });
                        self.desugar_binding_pattern(
                            &rest.argument,
                            &ExprIR::Ident(temp),
                            mutable,
                            out,
                        );
                    }
                }
            }
            _ => {}
        }
    }

    /// Lower a top-level event handler arrow/function expression without treating its own
    /// parameter as shadowing `keydown_param`.
    pub fn lower_event_handler_expr(&mut self, expr: &Expression<'a>) -> ExprIR {
        let unwrapped = unwrap_expr(expr);
        match unwrapped {
            Expression::ArrowFunctionExpression(arrow) => {
                let (params, param_desugars) = self.lower_formal_params_desugared(&arrow.params);
                let body = if arrow.expression
                    && let Some(Statement::ExpressionStatement(stmt)) =
                        arrow.body.statements.first()
                {
                    let lowered_expr = self.lower_expr(&stmt.expression);
                    if param_desugars.is_empty() {
                        ArrowBody::Expr(Box::new(lowered_expr))
                    } else {
                        let mut stmts = param_desugars;
                        stmts.push(StmtIR::Return(Some(lowered_expr)));
                        ArrowBody::Block(stmts)
                    }
                } else {
                    let mut stmts = param_desugars;
                    stmts.extend(self.lower_stmts(&arrow.body.statements));
                    ArrowBody::Block(stmts)
                };
                ExprIR::ArrowFn {
                    params,
                    body,
                    is_async: arrow.r#async,
                }
            }
            Expression::FunctionExpression(func) => {
                let (params, mut body) = self.lower_formal_params_desugared(&func.params);
                if let Some(b) = &func.body {
                    body.extend(self.lower_stmts(&b.statements));
                }
                ExprIR::ArrowFn {
                    params,
                    body: ArrowBody::Block(body),
                    is_async: func.r#async,
                }
            }
            other => self.lower_expr(other),
        }
    }

    /// Lower an expression into `ExprIR`.
    pub fn lower_expr(&mut self, expr: &Expression<'a>) -> ExprIR {
        self.lower_expr_with_hint(expr, None)
    }

    /// Lower an expression into `ExprIR`, optionally attaching a struct type hint to an object literal.
    pub fn lower_expr_with_hint(
        &mut self,
        expr: &Expression<'a>,
        type_hint: Option<&str>,
    ) -> ExprIR {
        let expr = unwrap_expr(expr);
        match expr {
            Expression::StringLiteral(s) => ExprIR::StringLit(s.value.to_string()),
            Expression::NumericLiteral(n) => ExprIR::NumberLit(n.value),
            Expression::BooleanLiteral(b) => ExprIR::BoolLit(b.value),
            Expression::NullLiteral(_) => ExprIR::NullLit,
            Expression::RegExpLiteral(re) => ExprIR::RegExpLit {
                pattern: re.regex.pattern.to_string(),
                flags: re.regex.flags.to_string(),
            },
            Expression::BigIntLiteral(n) => {
                let parsed = n.raw.parse::<f64>().unwrap_or(0.0);
                ExprIR::NumberLit(parsed)
            }
            Expression::ThisExpression(_) => ExprIR::Ident("this".to_string()),
            Expression::Super(_) => ExprIR::Ident("super".to_string()),
            Expression::MetaProperty(_) => ExprIR::ImportMeta,
            Expression::Identifier(id) => {
                if id.name == "undefined" {
                    return ExprIR::NullLit;
                }
                if is_browser_api_root(id.name.as_str()) {
                    if matches!(id.name.as_str(), "document" | "navigator") {
                        self.record_browser_api_warning(id.span, id.name.as_str());
                        return ExprIR::Ident(id.name.to_string());
                    }
                    return self.emit_browser_api_warning(
                        id.span,
                        id.name.as_str(),
                        "direct browser global reference",
                    );
                }
                if let Some(const_name) = self.shader_imports.and_then(|m| m.get(id.name.as_str()))
                {
                    return ExprIR::Ident(const_name.clone());
                }
                if let Some(asset_path) = self.asset_imports.and_then(|m| m.get(id.name.as_str())) {
                    return ExprIR::StringLit(asset_path.clone());
                }
                ExprIR::Ident(id.name.to_string())
            }
            Expression::StaticMemberExpression(member) => {
                if matches!(unwrap_expr(&member.object), Expression::Super(_)) {
                    return ExprIR::SuperMember(member.property.name.to_string());
                }
                if let Expression::Identifier(id) = unwrap_expr(&member.object)
                    && let Some(scoped) = self
                        .css_modules
                        .and_then(|m| m.get(id.name.as_str()))
                        .and_then(|classes| classes.get(member.property.name.as_str()))
                {
                    return ExprIR::StringLit(scoped.clone());
                }
                if is_event_target_value(member) {
                    return ExprIR::EventTargetValue;
                }
                if is_event_target_checked(member) {
                    return ExprIR::EventTargetChecked;
                }
                if self.is_keydown_event_key(member) {
                    return ExprIR::EventKey;
                }
                if let Some(api_name) = match_browser_api_expr(expr) {
                    if is_webgpu_api(&api_name) {
                        self.record_wgpu_ported_info(member.span);
                        return lower_bridged_member_chain(expr, self);
                    }
                    if is_bridged_browser_api(&api_name) {
                        self.record_browser_api_warning(member.span, &api_name);
                        return lower_bridged_member_chain(expr, self);
                    }
                    return self.emit_browser_api_warning(
                        member.span,
                        &api_name,
                        "browser-only API",
                    );
                }
                ExprIR::Member {
                    object: Box::new(self.lower_expr(&member.object)),
                    property: member.property.name.to_string(),
                }
            }
            Expression::ComputedMemberExpression(member) => {
                if let Expression::Identifier(id) = unwrap_expr(&member.object)
                    && let Expression::StringLiteral(key) = unwrap_expr(&member.expression)
                    && let Some(scoped) = self
                        .css_modules
                        .and_then(|m| m.get(id.name.as_str()))
                        .and_then(|classes| classes.get(key.value.as_str()))
                {
                    return ExprIR::StringLit(scoped.clone());
                }
                if let Some(api_name) = match_browser_api_expr(expr) {
                    if is_webgpu_api(&api_name) {
                        self.record_wgpu_ported_info(member.span);
                        return ExprIR::Index {
                            object: Box::new(lower_bridged_member_chain(&member.object, self)),
                            index: Box::new(self.lower_expr(&member.expression)),
                        };
                    }
                    if is_bridged_browser_api(&api_name) {
                        self.record_browser_api_warning(member.span, &api_name);
                        return ExprIR::Index {
                            object: Box::new(lower_bridged_member_chain(&member.object, self)),
                            index: Box::new(self.lower_expr(&member.expression)),
                        };
                    }
                    return self.emit_browser_api_warning(
                        member.span,
                        &api_name,
                        "browser-only API",
                    );
                }
                ExprIR::Index {
                    object: Box::new(self.lower_expr(&member.object)),
                    index: Box::new(self.lower_expr(&member.expression)),
                }
            }
            Expression::PrivateFieldExpression(field) => ExprIR::Member {
                object: Box::new(self.lower_expr(&field.object)),
                property: field.field.name.to_string(),
            },
            Expression::BinaryExpression(bin) => {
                if bin.operator == BinaryOperator::Instanceof {
                    let class_name = match unwrap_expr(&bin.right) {
                        Expression::Identifier(id) => id.name.to_string(),
                        other => self.source_file.slice_span(other.span()).to_string(),
                    };
                    return ExprIR::InstanceOf {
                        expr: Box::new(self.lower_expr(&bin.left)),
                        class_name,
                    };
                }
                let op = match bin.operator {
                    BinaryOperator::Addition => BinaryOp::Add,
                    BinaryOperator::Subtraction => BinaryOp::Sub,
                    BinaryOperator::Multiplication => BinaryOp::Mul,
                    BinaryOperator::Division => BinaryOp::Div,
                    BinaryOperator::Remainder => BinaryOp::Mod,
                    BinaryOperator::Exponential => BinaryOp::Pow,
                    BinaryOperator::BitwiseAnd => BinaryOp::BitAnd,
                    BinaryOperator::BitwiseOR => BinaryOp::BitOr,
                    BinaryOperator::BitwiseXOR => BinaryOp::BitXor,
                    BinaryOperator::ShiftLeft => BinaryOp::Shl,
                    BinaryOperator::ShiftRight => BinaryOp::Shr,
                    BinaryOperator::ShiftRightZeroFill => BinaryOp::UShr,
                    BinaryOperator::StrictEquality | BinaryOperator::Equality => BinaryOp::Eq,
                    BinaryOperator::StrictInequality | BinaryOperator::Inequality => BinaryOp::Ne,
                    BinaryOperator::LessThan => BinaryOp::Lt,
                    BinaryOperator::LessEqualThan => BinaryOp::Le,
                    BinaryOperator::GreaterThan => BinaryOp::Gt,
                    BinaryOperator::GreaterEqualThan => BinaryOp::Ge,
                    _ => {
                        return ExprIR::Unsupported {
                            source: self.source_file.slice_span(bin.span).to_string(),
                            reason: format!("unsupported binary operator {:?}", bin.operator),
                        };
                    }
                };
                ExprIR::Binary {
                    op,
                    left: Box::new(self.lower_expr(&bin.left)),
                    right: Box::new(self.lower_expr(&bin.right)),
                }
            }
            Expression::LogicalExpression(log) => {
                let op = match log.operator {
                    LogicalOperator::And => BinaryOp::And,
                    LogicalOperator::Or => BinaryOp::Or,
                    LogicalOperator::Coalesce => BinaryOp::NullishCoalesce,
                };
                ExprIR::Binary {
                    op,
                    left: Box::new(self.lower_expr(&log.left)),
                    right: Box::new(self.lower_expr(&log.right)),
                }
            }
            Expression::UnaryExpression(un) => match un.operator {
                UnaryOperator::Void => self.lower_expr(&un.argument),
                UnaryOperator::LogicalNot => ExprIR::Unary {
                    op: UnaryOp::Not,
                    operand: Box::new(self.lower_expr(&un.argument)),
                },
                UnaryOperator::UnaryNegation => ExprIR::Unary {
                    op: UnaryOp::Neg,
                    operand: Box::new(self.lower_expr(&un.argument)),
                },
                UnaryOperator::UnaryPlus => ExprIR::Unary {
                    op: UnaryOp::Plus,
                    operand: Box::new(self.lower_expr(&un.argument)),
                },
                UnaryOperator::BitwiseNot => ExprIR::Unary {
                    op: UnaryOp::BitNot,
                    operand: Box::new(self.lower_expr(&un.argument)),
                },
                UnaryOperator::Typeof => ExprIR::Unary {
                    op: UnaryOp::TypeOf,
                    operand: Box::new(self.lower_expr(&un.argument)),
                },
                UnaryOperator::Delete => ExprIR::Delete(Box::new(self.lower_expr(&un.argument))),
            },
            Expression::ConditionalExpression(cond) => ExprIR::Conditional {
                test: Box::new(self.lower_expr(&cond.test)),
                consequent: Box::new(self.lower_expr(&cond.consequent)),
                alternate: Box::new(self.lower_expr(&cond.alternate)),
            },
            Expression::TemplateLiteral(tpl) => {
                let mut parts = Vec::new();
                for (i, quasi) in tpl.quasis.iter().enumerate() {
                    let cooked = quasi
                        .value
                        .cooked
                        .as_ref()
                        .map(|s| s.to_string())
                        .unwrap_or_else(|| quasi.value.raw.to_string());
                    if !cooked.is_empty() {
                        parts.push(TemplatePart::Literal(cooked));
                    }
                    if let Some(expr) = tpl.expressions.get(i) {
                        parts.push(TemplatePart::Expr(self.lower_expr(expr)));
                    }
                }
                ExprIR::Template(parts)
            }
            Expression::ArrayExpression(arr) => {
                let mut items = Vec::new();
                for elem in &arr.elements {
                    match elem {
                        ArrayExpressionElement::SpreadElement(spread) => {
                            items.push(SpreadItem::Spread(self.lower_expr(&spread.argument)));
                        }
                        ArrayExpressionElement::Elision(_) => {
                            items.push(SpreadItem::Item(ExprIR::NullLit));
                        }
                        _ => {
                            if let Some(inner) = elem.as_expression() {
                                items.push(SpreadItem::Item(
                                    self.lower_expr_with_hint(inner, type_hint),
                                ));
                            }
                        }
                    }
                }
                ExprIR::ArrayLit(items)
            }
            Expression::ObjectExpression(obj) => {
                let mut spread = None;
                let mut extra_spreads = Vec::new();
                let mut fields = Vec::new();
                let mut computed_fields = Vec::new();
                for prop in &obj.properties {
                    match prop {
                        ObjectPropertyKind::SpreadProperty(s) => {
                            let lowered = self.lower_expr(&s.argument);
                            if spread.is_none() {
                                spread = Some(Box::new(lowered));
                            } else {
                                extra_spreads.push(lowered);
                            }
                        }
                        ObjectPropertyKind::ObjectProperty(p) => {
                            if p.computed
                                && let Some(key_expr) = p.key.as_expression()
                            {
                                let key = self.lower_expr(key_expr);
                                let value = self.lower_expr(&p.value);
                                computed_fields.push((key, value));
                                continue;
                            }
                            let Some(key) = property_key_name(&p.key) else {
                                continue;
                            };
                            let value = self.lower_expr(&p.value);
                            fields.push(ObjectFieldIR { key, value });
                        }
                    }
                }
                ExprIR::ObjectLit {
                    type_hint: type_hint.map(str::to_string),
                    spread,
                    extra_spreads,
                    fields,
                    computed_fields,
                }
            }
            Expression::ArrowFunctionExpression(arrow) => {
                let tp = collect_ts_type_params(arrow.type_parameters.as_deref());
                let (mut params, param_desugars) =
                    self.lower_formal_params_desugared(&arrow.params);
                let prev_keydown = if params
                    .iter()
                    .any(|p| self.keydown_param.as_deref() == Some(p.name.as_str()))
                {
                    self.keydown_param.take()
                } else {
                    None
                };
                let mut body = if arrow.expression
                    && let Some(Statement::ExpressionStatement(stmt)) =
                        arrow.body.statements.first()
                {
                    let lowered_expr = self.lower_expr(&stmt.expression);
                    if param_desugars.is_empty() {
                        ArrowBody::Expr(Box::new(lowered_expr))
                    } else {
                        let mut stmts = param_desugars;
                        stmts.push(StmtIR::Return(Some(lowered_expr)));
                        ArrowBody::Block(stmts)
                    }
                } else {
                    let mut stmts = param_desugars;
                    stmts.extend(self.lower_stmts(&arrow.body.statements));
                    ArrowBody::Block(stmts)
                };
                if prev_keydown.is_some() {
                    self.keydown_param = prev_keydown;
                }
                if !tp.is_empty() {
                    for p in &mut params {
                        p.ty = p.ty.take().map(|t| erase_type_params(t, &tp));
                        if let Some(default_val) = &mut p.default_value {
                            erase_type_params_in_expr(default_val, &tp);
                        }
                    }
                    match &mut body {
                        ArrowBody::Expr(e) => erase_type_params_in_expr(e, &tp),
                        ArrowBody::Block(stmts) => erase_type_params_in_stmts(stmts, &tp),
                    }
                }
                ExprIR::ArrowFn {
                    params,
                    body,
                    is_async: arrow.r#async,
                }
            }
            Expression::FunctionExpression(func) => {
                let tp = collect_ts_type_params(func.type_parameters.as_deref());
                let (mut params, param_desugars) = self.lower_formal_params_desugared(&func.params);
                let prev_keydown = if params
                    .iter()
                    .any(|p| self.keydown_param.as_deref() == Some(p.name.as_str()))
                {
                    self.keydown_param.take()
                } else {
                    None
                };
                let mut body = param_desugars;
                body.extend(
                    func.body
                        .as_ref()
                        .map(|b| self.lower_stmts(&b.statements))
                        .unwrap_or_default(),
                );
                if prev_keydown.is_some() {
                    self.keydown_param = prev_keydown;
                }
                if !tp.is_empty() {
                    for p in &mut params {
                        p.ty = p.ty.take().map(|t| erase_type_params(t, &tp));
                        if let Some(default_val) = &mut p.default_value {
                            erase_type_params_in_expr(default_val, &tp);
                        }
                    }
                    erase_type_params_in_stmts(&mut body, &tp);
                }
                ExprIR::ArrowFn {
                    params,
                    body: ArrowBody::Block(body),
                    is_async: func.r#async,
                }
            }
            Expression::AwaitExpression(await_expr) => {
                ExprIR::Await(Box::new(self.lower_expr(&await_expr.argument)))
            }
            Expression::CallExpression(call) => self.lower_call(call),
            Expression::ChainExpression(chain) => self.lower_chain_element(&chain.expression),
            Expression::NewExpression(new_expr) => {
                if let Expression::Identifier(id) = unwrap_expr(&new_expr.callee)
                    && matches!(
                        id.name.as_str(),
                        "AudioContext"
                            | "webkitAudioContext"
                            | "ResizeObserver"
                            | "IntersectionObserver"
                    )
                {
                    self.record_browser_api_warning(new_expr.span, id.name.as_str());
                }
                let callee = Box::new(self.lower_expr(&new_expr.callee));
                let args = self.lower_arguments(&new_expr.arguments);
                ExprIR::New { callee, args }
            }
            Expression::UpdateExpression(u) => ExprIR::Update {
                target: Box::new(self.lower_simple_assignment_target(&u.argument)),
                op: match u.operator {
                    UpdateOperator::Increment => UpdateOp::Inc,
                    UpdateOperator::Decrement => UpdateOp::Dec,
                },
                prefix: u.prefix,
            },
            Expression::AssignmentExpression(assign) => ExprIR::Assign {
                target: Box::new(self.lower_assignment_target(&assign.left)),
                op: lower_assign_op(assign.operator),
                value: Box::new(self.lower_expr(&assign.right)),
            },
            other => ExprIR::Unsupported {
                source: self.source_file.slice_span(other.span()).to_string(),
                reason: "unsupported expression".to_string(),
            },
        }
    }

    fn lower_chain_element(&mut self, element: &ChainElement<'a>) -> ExprIR {
        match element {
            ChainElement::StaticMemberExpression(member) => ExprIR::OptionalChain {
                object: Box::new(self.lower_chain_expr(&member.object)),
                op: OptionalChainOp::Member(member.property.name.to_string()),
            },
            ChainElement::ComputedMemberExpression(member) => ExprIR::OptionalChain {
                object: Box::new(self.lower_chain_expr(&member.object)),
                op: OptionalChainOp::Index(Box::new(self.lower_expr(&member.expression))),
            },
            ChainElement::PrivateFieldExpression(field) => ExprIR::OptionalChain {
                object: Box::new(self.lower_chain_expr(&field.object)),
                op: OptionalChainOp::Member(field.field.name.to_string()),
            },
            ChainElement::CallExpression(call) => self.lower_chain_call(call),
            ChainElement::TSNonNullExpression(nn) => self.lower_chain_expr(&nn.expression),
        }
    }

    fn lower_chain_expr(&mut self, expr: &Expression<'a>) -> ExprIR {
        let expr = unwrap_expr(expr);
        match expr {
            Expression::ChainExpression(chain) => self.lower_chain_element(&chain.expression),
            Expression::StaticMemberExpression(member)
                if member.optional || chain_has_optional(&member.object) =>
            {
                ExprIR::OptionalChain {
                    object: Box::new(self.lower_chain_expr(&member.object)),
                    op: OptionalChainOp::Member(member.property.name.to_string()),
                }
            }
            Expression::ComputedMemberExpression(member)
                if member.optional || chain_has_optional(&member.object) =>
            {
                ExprIR::OptionalChain {
                    object: Box::new(self.lower_chain_expr(&member.object)),
                    op: OptionalChainOp::Index(Box::new(self.lower_expr(&member.expression))),
                }
            }
            Expression::PrivateFieldExpression(field)
                if field.optional || chain_has_optional(&field.object) =>
            {
                ExprIR::OptionalChain {
                    object: Box::new(self.lower_chain_expr(&field.object)),
                    op: OptionalChainOp::Member(field.field.name.to_string()),
                }
            }
            Expression::CallExpression(call)
                if call.optional || chain_has_optional(&call.callee) =>
            {
                self.lower_chain_call(call)
            }
            other => self.lower_expr(other),
        }
    }

    fn lower_chain_call(&mut self, call: &CallExpression<'a>) -> ExprIR {
        let callee = unwrap_expr(&call.callee);
        let args = self.lower_arguments(&call.arguments);
        if let Expression::StaticMemberExpression(member) = callee
            && !call.optional
        {
            return ExprIR::OptionalChain {
                object: Box::new(self.lower_chain_expr(&member.object)),
                op: OptionalChainOp::MethodCall {
                    method: member.property.name.to_string(),
                    args,
                },
            };
        }
        ExprIR::OptionalChain {
            object: Box::new(self.lower_chain_expr(callee)),
            op: OptionalChainOp::Call(args),
        }
    }

    fn is_keydown_event_key(&self, member: &oxc_ast::ast::StaticMemberExpression<'_>) -> bool {
        let Some(param) = self.keydown_param.as_deref() else {
            return false;
        };
        if member.property.name != "key" {
            return false;
        }
        matches!(unwrap_expr(&member.object), Expression::Identifier(id) if id.name == param)
    }

    fn lower_call(&mut self, call: &CallExpression<'a>) -> ExprIR {
        let callee = unwrap_expr(&call.callee);

        if matches!(callee, Expression::Super(_)) {
            return ExprIR::SuperCall(self.lower_arguments(&call.arguments));
        }
        if let Expression::StaticMemberExpression(member) = callee
            && matches!(unwrap_expr(&member.object), Expression::Super(_))
        {
            let args = self.lower_arguments(&call.arguments);
            return ExprIR::MethodCall {
                receiver: Box::new(ExprIR::Ident("super".to_string())),
                method: member.property.name.to_string(),
                args,
            };
        }

        if let Some(api_name) = match_browser_api_expr(callee) {
            if is_webgpu_api(&api_name) {
                self.record_wgpu_ported_info(call.span);
                if let Expression::StaticMemberExpression(member) = callee {
                    let receiver = Box::new(lower_bridged_member_chain(&member.object, self));
                    let method = member.property.name.to_string();
                    let args = self.lower_arguments(&call.arguments);
                    return ExprIR::MethodCall {
                        receiver,
                        method,
                        args,
                    };
                }
            }
            if is_bridged_browser_api(&api_name) {
                self.record_browser_api_warning(call.span, &api_name);
                if let Expression::StaticMemberExpression(member) = callee {
                    let receiver = Box::new(lower_bridged_member_chain(&member.object, self));
                    let method = member.property.name.to_string();
                    let args = self.lower_arguments(&call.arguments);
                    return ExprIR::MethodCall {
                        receiver,
                        method,
                        args,
                    };
                }
            } else {
                return self.emit_browser_api_warning(
                    call.span,
                    &api_name,
                    "browser-only API call",
                );
            }
        }

        if let Expression::Identifier(id) = callee
            && matches!(
                id.name.as_str(),
                "requestAnimationFrame" | "cancelAnimationFrame"
            )
        {
            self.record_browser_api_warning(call.span, id.name.as_str());
        }
        if let Expression::StaticMemberExpression(member) = callee
            && member.property.name == "getContext"
        {
            self.record_browser_api_warning(call.span, "HTMLCanvasElement.getContext");
        }

        if is_stop_propagation_call(callee)
            || (matches!(callee, Expression::StaticMemberExpression(m) if m.property.name == "stopPropagation"))
        {
            return ExprIR::StopPropagation;
        }

        if let Expression::Identifier(id) = callee {
            if id.name == "fetch" {
                return self.lower_fetch(call);
            }
            if id.name == "rustyNative"
                && let Some(first) = call.arguments.first().and_then(|a| a.as_expression())
                && let Expression::StringLiteral(s) = unwrap_expr(first)
            {
                return ExprIR::NativeRust(s.value.to_string());
            }
        }

        match callee {
            Expression::StaticMemberExpression(member) => {
                let receiver = Box::new(self.lower_expr(&member.object));
                let method = member.property.name.to_string();
                let args = self.lower_arguments(&call.arguments);
                ExprIR::MethodCall {
                    receiver,
                    method,
                    args,
                }
            }
            _ => {
                let callee_ir = Box::new(self.lower_expr(callee));
                let args = self.lower_arguments(&call.arguments);
                ExprIR::Call {
                    callee: callee_ir,
                    args,
                }
            }
        }
    }

    fn lower_fetch(&mut self, call: &CallExpression<'a>) -> ExprIR {
        let url = call
            .arguments
            .first()
            .and_then(|a| a.as_expression())
            .map(|e| self.lower_expr(e))
            .unwrap_or_else(|| ExprIR::StringLit(String::new()));

        let mut method = None;
        let mut headers = None;
        let mut body = None;

        if let Some(opts) = call.arguments.get(1).and_then(|a| a.as_expression())
            && let Expression::ObjectExpression(obj) = unwrap_expr(opts)
        {
            for prop in &obj.properties {
                if let ObjectPropertyKind::ObjectProperty(p) = prop
                    && let Some(key) = property_key_name(&p.key)
                {
                    match key.as_str() {
                        "method" => {
                            if let Expression::StringLiteral(s) = unwrap_expr(&p.value) {
                                method = Some(s.value.to_string());
                            }
                        }
                        "headers" => {
                            headers = Some(Box::new(self.lower_expr(&p.value)));
                        }
                        "body" => {
                            body = Some(Box::new(self.lower_expr(&p.value)));
                        }
                        _ => {}
                    }
                }
            }
        }

        ExprIR::Fetch {
            url: Box::new(url),
            method,
            headers,
            body,
        }
    }

    fn lower_arguments(&mut self, args: &[Argument<'a>]) -> Vec<ExprIR> {
        args.iter()
            .filter_map(|arg| match arg {
                Argument::SpreadElement(s) => {
                    Some(ExprIR::Spread(Box::new(self.lower_expr(&s.argument))))
                }
                other => other.as_expression().map(|e| self.lower_expr(e)),
            })
            .collect()
    }

    fn lower_assignment_target(&mut self, target: &AssignmentTarget<'a>) -> ExprIR {
        match target {
            AssignmentTarget::AssignmentTargetIdentifier(id) => ExprIR::Ident(id.name.to_string()),
            AssignmentTarget::StaticMemberExpression(member) => ExprIR::Member {
                object: Box::new(self.lower_expr(&member.object)),
                property: member.property.name.to_string(),
            },
            AssignmentTarget::ComputedMemberExpression(member) => ExprIR::Index {
                object: Box::new(self.lower_expr(&member.object)),
                index: Box::new(self.lower_expr(&member.expression)),
            },
            other => ExprIR::Unsupported {
                source: self.source_file.slice_span(other.span()).to_string(),
                reason: "unsupported assignment target".to_string(),
            },
        }
    }

    fn lower_simple_assignment_target(&mut self, target: &SimpleAssignmentTarget<'a>) -> ExprIR {
        match target {
            SimpleAssignmentTarget::AssignmentTargetIdentifier(id) => {
                ExprIR::Ident(id.name.to_string())
            }
            SimpleAssignmentTarget::StaticMemberExpression(member) => ExprIR::Member {
                object: Box::new(self.lower_expr(&member.object)),
                property: member.property.name.to_string(),
            },
            SimpleAssignmentTarget::ComputedMemberExpression(member) => ExprIR::Index {
                object: Box::new(self.lower_expr(&member.object)),
                index: Box::new(self.lower_expr(&member.expression)),
            },
            other => ExprIR::Unsupported {
                source: self.source_file.slice_span(other.span()).to_string(),
                reason: "unsupported update target".to_string(),
            },
        }
    }

    /// Lower formal parameters with default values, rest parameters, and destructured parameter desugaring.
    pub fn lower_formal_params_desugared(
        &mut self,
        params: &oxc_ast::ast::FormalParameters<'a>,
    ) -> (Vec<ParamIR>, Vec<StmtIR>) {
        let mut out_params =
            Vec::with_capacity(params.items.len() + usize::from(params.rest.is_some()));
        let mut desugars = Vec::new();
        for (idx, param) in params.items.iter().enumerate() {
            match &param.pattern.kind {
                BindingPatternKind::BindingIdentifier(id) => {
                    let mut ty = binding_pattern_type(&param.pattern);
                    if param.pattern.optional
                        && let Some(inner) = ty.take()
                    {
                        ty = Some(if matches!(inner, TypeIR::Option(_)) {
                            inner
                        } else {
                            TypeIR::Option(Box::new(inner))
                        });
                    }
                    if ty.as_ref().is_none_or(|t| !crate::tsrs_expr::is_concrete_tsrs_type(t))
                        && let Some(t) = self.tsrs_type_at(id.span.start, id.span.end)
                    {
                        ty = Some(t);
                    }
                    out_params.push(ParamIR {
                        name: id.name.to_string(),
                        ty,
                        default_value: None,
                    });
                }
                BindingPatternKind::AssignmentPattern(assign) => {
                    let default_expr = self.lower_expr(&assign.right);
                    let inferred_default_ty =
                        crate::lower_types::infer_type_from_expr(&default_expr, &HashMap::new());
                    let ty = binding_pattern_type(&assign.left)
                        .or_else(|| binding_pattern_type(&param.pattern))
                        .or_else(|| {
                            (inferred_default_ty != TypeIR::Any).then_some(inferred_default_ty)
                        });
                    if let Some(name) = binding_ident_name(&assign.left) {
                        out_params.push(ParamIR {
                            name,
                            ty,
                            default_value: Some(default_expr),
                        });
                    } else {
                        let tmp = format!("arg{idx}");
                        self.desugar_binding_pattern(
                            &assign.left,
                            &ExprIR::Ident(tmp.clone()),
                            false,
                            &mut desugars,
                        );
                        out_params.push(ParamIR {
                            name: tmp,
                            ty,
                            default_value: Some(default_expr),
                        });
                    }
                }
                _ => {
                    let tmp = format!("arg{idx}");
                    let ty = binding_pattern_type(&param.pattern);
                    self.desugar_binding_pattern(
                        &param.pattern,
                        &ExprIR::Ident(tmp.clone()),
                        false,
                        &mut desugars,
                    );
                    out_params.push(ParamIR {
                        name: tmp,
                        ty,
                        default_value: None,
                    });
                }
            }
        }
        if let Some(rest_el) = &params.rest {
            let ty = Some(rest_param_type(&rest_el.argument));
            if let Some(name) = binding_ident_name(&rest_el.argument) {
                out_params.push(ParamIR {
                    name,
                    ty,
                    default_value: None,
                });
            } else {
                let tmp = format!("arg{}", params.items.len());
                self.desugar_binding_pattern(
                    &rest_el.argument,
                    &ExprIR::Ident(tmp.clone()),
                    false,
                    &mut desugars,
                );
                out_params.push(ParamIR {
                    name: tmp,
                    ty,
                    default_value: None,
                });
            }
        }
        (out_params, desugars)
    }

    fn record_wgpu_ported_info(&mut self, span: oxc_span::Span) {
        let diag = Diagnostic::info(
            "RUSTY_WGPU_PORTED",
            "WebGPU `navigator.gpu` maps natively to Rusty's wgpu backend",
        )
        .with_span(self.source_file.source_span(span))
        .with_snippet(self.source_file.line_snippet(span));
        self.diagnostics.push(diag);
    }

    fn record_browser_api_warning(&mut self, span: oxc_span::Span, api_name: &str) {
        let diag = Diagnostic::warning(
            "RUSTY_BROWSER_API",
            format!(
                "Browser-only API `{api_name}` has no direct native equivalent (emitted with typed runtime bridge stub)"
            ),
        )
        .with_span(self.source_file.source_span(span))
        .with_snippet(self.source_file.line_snippet(span))
        .with_suggestion("Replace with a native Rust implementation via // @rusty-native");
        self.diagnostics.push(diag);
    }

    fn emit_browser_api_warning(
        &mut self,
        span: oxc_span::Span,
        api_name: &str,
        context: &str,
    ) -> ExprIR {
        let source = self.source_file.slice_span(span).to_string();
        if api_name == "navigator.gpu" || api_name.starts_with("navigator.gpu.") {
            let diag = Diagnostic::info(
                "RUSTY_WGPU_PORTED",
                "WebGPU `navigator.gpu` maps natively to Rusty's wgpu backend",
            )
            .with_span(self.source_file.source_span(span))
            .with_snippet(self.source_file.line_snippet(span));
            self.diagnostics.push(diag);

            return ExprIR::Unsupported {
                source,
                reason: "WebGPU `navigator.gpu` maps natively to Rusty's wgpu backend".to_string(),
            };
        }

        let diag = Diagnostic::warning(
            "RUSTY_BROWSER_API",
            format!("Browser-only API `{api_name}` is not directly available on native targets"),
        )
        .with_span(self.source_file.source_span(span))
        .with_snippet(self.source_file.line_snippet(span))
        .with_suggestion("Use a // @rusty-native escape hatch or native storage module");
        self.diagnostics.push(diag);

        ExprIR::Unsupported {
            source,
            reason: format!("{context}: {api_name}"),
        }
    }
}

/// Unwrap transparent syntactic/type wrappers around an expression.
pub fn unwrap_expr<'e, 'a>(mut expr: &'e Expression<'a>) -> &'e Expression<'a> {
    loop {
        expr = match expr {
            Expression::ParenthesizedExpression(p) => &p.expression,
            Expression::TSAsExpression(t) => &t.expression,
            Expression::TSSatisfiesExpression(t) => &t.expression,
            Expression::TSNonNullExpression(t) => &t.expression,
            Expression::TSTypeAssertion(t) => &t.expression,
            Expression::TSInstantiationExpression(t) => &t.expression,
            Expression::ChainExpression(c) => match &c.expression {
                ChainElement::StaticMemberExpression(_)
                | ChainElement::ComputedMemberExpression(_)
                | ChainElement::PrivateFieldExpression(_)
                | ChainElement::CallExpression(_) => return expr,
                ChainElement::TSNonNullExpression(t) => &t.expression,
            },
            _ => return expr,
        };
    }
}

fn extract_as_assertion_type(expr: &Expression<'_>) -> Option<TypeIR> {
    match expr {
        Expression::ParenthesizedExpression(p) => extract_as_assertion_type(&p.expression),
        Expression::TSAsExpression(t) => {
            if is_ts_const_type(&t.type_annotation) {
                None
            } else {
                Some(lower_ts_type(&t.type_annotation))
            }
        }
        Expression::TSTypeAssertion(t) => {
            if is_ts_const_type(&t.type_annotation) {
                None
            } else {
                Some(lower_ts_type(&t.type_annotation))
            }
        }
        _ => None,
    }
}

fn named_type_hint(ty: &TypeIR) -> Option<String> {
    match ty {
        TypeIR::Named(name) => Some(name.clone()),
        TypeIR::Array(inner) => named_type_hint(inner),
        TypeIR::Option(inner) => named_type_hint(inner),
        _ => None,
    }
}

/// Lower formal parameters (including rest parameters) from a function or arrow expression into `ParamIR` values.
pub fn lower_formal_params(params: &oxc_ast::ast::FormalParameters<'_>) -> Vec<ParamIR> {
    let mut out: Vec<ParamIR> = params
        .items
        .iter()
        .enumerate()
        .map(|(idx, param)| match &param.pattern.kind {
            BindingPatternKind::BindingIdentifier(id) => {
                let mut ty = binding_pattern_type(&param.pattern);
                if param.pattern.optional
                    && let Some(inner) = ty.take()
                {
                    ty = Some(if matches!(inner, TypeIR::Option(_)) {
                        inner
                    } else {
                        TypeIR::Option(Box::new(inner))
                    });
                }
                ParamIR {
                    name: id.name.to_string(),
                    ty,
                    default_value: None,
                }
            }
            BindingPatternKind::AssignmentPattern(a) => {
                let name = binding_ident_name(&a.left).unwrap_or_else(|| format!("arg{idx}"));
                let default_value = literal_default_expr(&a.right);
                let inferred_ty = default_value.as_ref().and_then(|e| {
                    let t = crate::lower_types::infer_type_from_expr(e, &HashMap::new());
                    (t != TypeIR::Any).then_some(t)
                });
                let ty = binding_pattern_type(&a.left)
                    .or_else(|| binding_pattern_type(&param.pattern))
                    .or(inferred_ty);
                ParamIR {
                    name,
                    ty,
                    default_value,
                }
            }
            _ => ParamIR {
                name: format!("arg{idx}"),
                ty: binding_pattern_type(&param.pattern),
                default_value: None,
            },
        })
        .collect();
    if let Some(rest_el) = &params.rest {
        let name = binding_ident_name(&rest_el.argument)
            .unwrap_or_else(|| format!("arg{}", params.items.len()));
        let ty = Some(rest_param_type(&rest_el.argument));
        out.push(ParamIR {
            name,
            ty,
            default_value: None,
        });
    }
    out
}

fn literal_default_expr(expr: &Expression<'_>) -> Option<ExprIR> {
    match unwrap_expr(expr) {
        Expression::NumericLiteral(n) => Some(ExprIR::NumberLit(n.value)),
        Expression::StringLiteral(s) => Some(ExprIR::StringLit(s.value.to_string())),
        Expression::BooleanLiteral(b) => Some(ExprIR::BoolLit(b.value)),
        Expression::NullLiteral(_) => Some(ExprIR::NullLit),
        Expression::ArrayExpression(arr) if arr.elements.is_empty() => {
            Some(ExprIR::ArrayLit(vec![]))
        }
        Expression::UnaryExpression(un) if un.operator == UnaryOperator::UnaryNegation => {
            if let Expression::NumericLiteral(n) = unwrap_expr(&un.argument) {
                Some(ExprIR::NumberLit(-n.value))
            } else {
                None
            }
        }
        _ => None,
    }
}

fn is_prevent_default_call(expr: &Expression<'_>) -> bool {
    if let Expression::CallExpression(call) = unwrap_expr(expr)
        && let Expression::StaticMemberExpression(member) = unwrap_expr(&call.callee)
    {
        return member.property.name == "preventDefault";
    }
    false
}

fn is_stop_propagation_call(expr: &Expression<'_>) -> bool {
    if let Expression::CallExpression(call) = unwrap_expr(expr)
        && let Expression::StaticMemberExpression(member) = unwrap_expr(&call.callee)
    {
        return member.property.name == "stopPropagation";
    }
    false
}

fn lower_assign_op(op: AssignmentOperator) -> AssignOp {
    match op {
        AssignmentOperator::Assign => AssignOp::Assign,
        AssignmentOperator::Addition => AssignOp::AddAssign,
        AssignmentOperator::Subtraction => AssignOp::SubAssign,
        AssignmentOperator::Multiplication => AssignOp::MulAssign,
        AssignmentOperator::Division => AssignOp::DivAssign,
        AssignmentOperator::Remainder => AssignOp::ModAssign,
        AssignmentOperator::BitwiseAnd => AssignOp::BitAndAssign,
        AssignmentOperator::BitwiseOR => AssignOp::BitOrAssign,
        AssignmentOperator::BitwiseXOR => AssignOp::BitXorAssign,
        AssignmentOperator::ShiftLeft => AssignOp::ShlAssign,
        AssignmentOperator::ShiftRight => AssignOp::ShrAssign,
        AssignmentOperator::ShiftRightZeroFill => AssignOp::UShrAssign,
        AssignmentOperator::LogicalNullish => AssignOp::NullishAssign,
        AssignmentOperator::LogicalOr => AssignOp::OrAssign,
        AssignmentOperator::LogicalAnd => AssignOp::AndAssign,
        _ => AssignOp::Assign,
    }
}

fn extract_local_void_or_plain_call(expr: &Expression<'_>) -> Option<String> {
    let mut inner = unwrap_expr(expr);
    if let Expression::UnaryExpression(un) = inner
        && un.operator == UnaryOperator::Void
    {
        inner = unwrap_expr(&un.argument);
    }
    if let Expression::CallExpression(call) = inner
        && call.arguments.is_empty()
        && let Expression::Identifier(id) = unwrap_expr(&call.callee)
    {
        return Some(id.name.to_string());
    }
    None
}

fn is_event_target_value(member: &oxc_ast::ast::StaticMemberExpression<'_>) -> bool {
    if member.property.name != "value" {
        return false;
    }
    if let Expression::StaticMemberExpression(target) = unwrap_expr(&member.object)
        && matches!(target.property.name.as_str(), "target" | "currentTarget")
        && let Expression::Identifier(ev) = unwrap_expr(&target.object)
    {
        return matches!(ev.name.as_str(), "e" | "ev" | "event" | "evt");
    }
    false
}

fn is_event_target_checked(member: &oxc_ast::ast::StaticMemberExpression<'_>) -> bool {
    if member.property.name != "checked" {
        return false;
    }
    if let Expression::StaticMemberExpression(target) = unwrap_expr(&member.object)
        && matches!(target.property.name.as_str(), "target" | "currentTarget")
        && let Expression::Identifier(ev) = unwrap_expr(&target.object)
    {
        return matches!(ev.name.as_str(), "e" | "ev" | "event" | "evt");
    }
    false
}

fn chain_has_optional(expr: &Expression<'_>) -> bool {
    let expr = unwrap_expr(expr);
    match expr {
        Expression::ChainExpression(_) => true,
        Expression::StaticMemberExpression(m) => m.optional || chain_has_optional(&m.object),
        Expression::ComputedMemberExpression(m) => m.optional || chain_has_optional(&m.object),
        Expression::PrivateFieldExpression(f) => f.optional || chain_has_optional(&f.object),
        Expression::CallExpression(c) => c.optional || chain_has_optional(&c.callee),
        _ => false,
    }
}

fn is_browser_api_root(ident: &str) -> bool {
    matches!(ident, "sessionStorage" | "document" | "navigator")
}

fn lower_bridged_member_chain<'a>(
    expr: &Expression<'a>,
    lowerer: &mut ExprLowerer<'a, '_>,
) -> ExprIR {
    match unwrap_expr(expr) {
        Expression::Identifier(id) => ExprIR::Ident(id.name.to_string()),
        Expression::StaticMemberExpression(m) => ExprIR::Member {
            object: Box::new(lower_bridged_member_chain(&m.object, lowerer)),
            property: m.property.name.to_string(),
        },
        other => lowerer.lower_expr(other),
    }
}

fn is_webgpu_api(api_name: &str) -> bool {
    api_name == "navigator.gpu" || api_name.starts_with("navigator.gpu.")
}

fn is_bridged_browser_api(api_name: &str) -> bool {
    api_name.starts_with("document.")
        || is_webgpu_api(api_name)
        || api_name == "navigator.userAgent"
        || api_name == "navigator.mediaDevices"
        || api_name.starts_with("navigator.mediaDevices.")
        || api_name.starts_with("window.innerWidth")
        || api_name.starts_with("window.innerHeight")
        || api_name == "window.location"
        || api_name.starts_with("window.location.")
        || api_name == "window.navigator"
        || api_name.starts_with("window.navigator.")
        || api_name == "window.document"
        || api_name.starts_with("window.document.")
        || api_name == "window.performance"
        || api_name.starts_with("window.performance.")
        || api_name.starts_with("window.AudioContext")
        || api_name.starts_with("window.webkitAudioContext")
        || api_name.starts_with("window.addEventListener")
        || api_name.starts_with("window.removeEventListener")
        || api_name.starts_with("window.devicePixelRatio")
        || api_name.starts_with("URL.createObjectURL")
        || api_name.starts_with("URL.revokeObjectURL")
}

fn match_browser_api_expr(expr: &Expression<'_>) -> Option<String> {
    let expr = unwrap_expr(expr);
    match expr {
        Expression::Identifier(id) if is_browser_api_root(id.name.as_str()) => {
            Some(id.name.to_string())
        }
        Expression::StaticMemberExpression(_) => {
            let root_chain = member_chain_prefix(expr)?;
            if matches!(
                root_chain.as_str(),
                "window.sessionStorage"
                    | "window.alert"
                    | "window.confirm"
                    | "window.prompt"
                    | "window.AudioContext"
                    | "window.webkitAudioContext"
                    | "window.addEventListener"
                    | "window.removeEventListener"
                    | "window.devicePixelRatio"
                    | "URL.createObjectURL"
                    | "URL.revokeObjectURL"
                    | "sessionStorage"
                    | "document"
                    | "navigator"
            ) {
                Some(full_member_chain(expr).unwrap_or(root_chain))
            } else {
                None
            }
        }
        Expression::ComputedMemberExpression(member) => match_browser_api_expr(&member.object),
        _ => None,
    }
}

fn member_chain_prefix(expr: &Expression<'_>) -> Option<String> {
    let mut parts = Vec::new();
    let mut cur = unwrap_expr(expr);
    loop {
        match cur {
            Expression::StaticMemberExpression(m) => {
                parts.push(m.property.name.as_str());
                cur = unwrap_expr(&m.object);
            }
            Expression::Identifier(id) => {
                parts.push(id.name.as_str());
                break;
            }
            _ => return None,
        }
    }
    parts.reverse();
    match parts.as_slice() {
        ["window", "sessionStorage", ..] => Some("window.sessionStorage".to_string()),
        ["window", "alert", ..] => Some("window.alert".to_string()),
        ["window", "confirm", ..] => Some("window.confirm".to_string()),
        ["window", "prompt", ..] => Some("window.prompt".to_string()),
        ["window", "AudioContext", ..] => Some("window.AudioContext".to_string()),
        ["window", "webkitAudioContext", ..] => Some("window.webkitAudioContext".to_string()),
        ["window", "addEventListener", ..] => Some("window.addEventListener".to_string()),
        ["window", "removeEventListener", ..] => Some("window.removeEventListener".to_string()),
        ["window", "devicePixelRatio", ..] => Some("window.devicePixelRatio".to_string()),
        ["URL", "createObjectURL", ..] => Some("URL.createObjectURL".to_string()),
        ["URL", "revokeObjectURL", ..] => Some("URL.revokeObjectURL".to_string()),
        ["sessionStorage", ..] => Some("sessionStorage".to_string()),
        ["document", ..] => Some("document".to_string()),
        ["navigator", ..] => Some("navigator".to_string()),
        _ => None,
    }
}

fn full_member_chain(expr: &Expression<'_>) -> Option<String> {
    let mut parts = Vec::new();
    let mut cur = unwrap_expr(expr);
    loop {
        match cur {
            Expression::StaticMemberExpression(m) => {
                parts.push(m.property.name.as_str());
                cur = unwrap_expr(&m.object);
            }
            Expression::Identifier(id) => {
                parts.push(id.name.as_str());
                break;
            }
            _ => return None,
        }
    }
    parts.reverse();
    Some(parts.join("."))
}

/// Return `true` if any statement in `stmts` contains a value-returning `return <expr>`.
fn stmts_contain_value_return(stmts: &[StmtIR]) -> bool {
    stmts.iter().any(|stmt| match stmt {
        StmtIR::Return(Some(_)) => true,
        StmtIR::If {
            consequent,
            alternate,
            ..
        } => {
            stmts_contain_value_return(consequent)
                || alternate.as_deref().is_some_and(stmts_contain_value_return)
        }
        StmtIR::While { body, .. } | StmtIR::For { body, .. } | StmtIR::ForOf { body, .. } => {
            stmts_contain_value_return(body)
        }
        StmtIR::Switch { cases, .. } => cases.iter().any(|c| stmts_contain_value_return(&c.body)),
        StmtIR::TryCatch {
            try_body,
            catch_body,
            finally_body,
            ..
        } => {
            stmts_contain_value_return(try_body)
                || stmts_contain_value_return(catch_body)
                || stmts_contain_value_return(finally_body)
        }
        StmtIR::Let { .. }
        | StmtIR::Assign { .. }
        | StmtIR::Expr(_)
        | StmtIR::Return(None)
        | StmtIR::Throw(_)
        | StmtIR::Break
        | StmtIR::Continue
        | StmtIR::PreventDefault
        | StmtIR::NativeRust(_) => false,
    })
}

/// Return `true` if any statement in `stmts` contains an `await` or `fetch` expression.
pub fn stmts_contain_async(stmts: &[StmtIR]) -> bool {
    stmts.iter().any(stmt_contains_async)
}

fn stmt_contains_async(stmt: &StmtIR) -> bool {
    match stmt {
        StmtIR::Let { init, .. } => expr_contains_async(init),
        StmtIR::Assign { target, value, .. } => {
            expr_contains_async(target) || expr_contains_async(value)
        }
        StmtIR::Expr(e) => expr_contains_async(e),
        StmtIR::Return(Some(e)) | StmtIR::Throw(e) => expr_contains_async(e),
        StmtIR::If {
            test,
            consequent,
            alternate,
        } => {
            expr_contains_async(test)
                || stmts_contain_async(consequent)
                || alternate.as_deref().is_some_and(stmts_contain_async)
        }
        StmtIR::While { test, body } => expr_contains_async(test) || stmts_contain_async(body),
        StmtIR::For {
            init,
            test,
            update,
            body,
        } => {
            init.as_deref().is_some_and(stmt_contains_async)
                || test.as_ref().is_some_and(expr_contains_async)
                || update.as_deref().is_some_and(stmt_contains_async)
                || stmts_contain_async(body)
        }
        StmtIR::ForOf { iterable, body, .. } => {
            expr_contains_async(iterable) || stmts_contain_async(body)
        }
        StmtIR::Switch {
            discriminant,
            cases,
        } => {
            expr_contains_async(discriminant)
                || cases.iter().any(|c| {
                    c.test.as_ref().is_some_and(expr_contains_async) || stmts_contain_async(&c.body)
                })
        }
        StmtIR::TryCatch {
            try_body,
            catch_body,
            finally_body,
            ..
        } => {
            stmts_contain_async(try_body)
                || stmts_contain_async(catch_body)
                || stmts_contain_async(finally_body)
        }
        StmtIR::Return(None)
        | StmtIR::Break
        | StmtIR::Continue
        | StmtIR::PreventDefault
        | StmtIR::NativeRust(_) => false,
    }
}

/// Return `true` if `expr` contains an `Await` or `Fetch` node.
pub fn expr_contains_async(expr: &ExprIR) -> bool {
    match expr {
        ExprIR::Await(_) | ExprIR::Fetch { .. } => true,
        ExprIR::Member { object, .. } => expr_contains_async(object),
        ExprIR::Index { object, index } => {
            expr_contains_async(object) || expr_contains_async(index)
        }
        ExprIR::Binary { left, right, .. } => {
            expr_contains_async(left) || expr_contains_async(right)
        }
        ExprIR::Unary { operand, .. } => expr_contains_async(operand),
        ExprIR::Conditional {
            test,
            consequent,
            alternate,
        } => {
            expr_contains_async(test)
                || expr_contains_async(consequent)
                || expr_contains_async(alternate)
        }
        ExprIR::Template(parts) => parts.iter().any(|p| match p {
            TemplatePart::Literal(_) => false,
            TemplatePart::Expr(e) => expr_contains_async(e),
        }),
        ExprIR::ArrayLit(items) => items.iter().any(|item| match item {
            SpreadItem::Item(e) | SpreadItem::Spread(e) => expr_contains_async(e),
        }),
        ExprIR::ObjectLit {
            spread,
            extra_spreads,
            fields,
            computed_fields,
            ..
        } => {
            spread.as_deref().is_some_and(expr_contains_async)
                || extra_spreads.iter().any(expr_contains_async)
                || fields.iter().any(|f| expr_contains_async(&f.value))
                || computed_fields
                    .iter()
                    .any(|(k, v)| expr_contains_async(k) || expr_contains_async(v))
        }
        ExprIR::Call { callee, args } | ExprIR::New { callee, args } => {
            expr_contains_async(callee) || args.iter().any(expr_contains_async)
        }
        ExprIR::Spread(inner) | ExprIR::InstanceOf { expr: inner, .. } => {
            expr_contains_async(inner)
        }
        ExprIR::MethodCall { receiver, args, .. } => {
            expr_contains_async(receiver) || args.iter().any(expr_contains_async)
        }
        ExprIR::OptionalChain { object, op } => {
            expr_contains_async(object)
                || match op {
                    OptionalChainOp::Member(_) => false,
                    OptionalChainOp::Index(idx) => expr_contains_async(idx),
                    OptionalChainOp::Call(args) | OptionalChainOp::MethodCall { args, .. } => {
                        args.iter().any(expr_contains_async)
                    }
                }
        }
        ExprIR::ArrowFn { body, is_async, .. } => {
            *is_async
                || match body {
                    ArrowBody::Expr(e) => expr_contains_async(e),
                    ArrowBody::Block(s) => stmts_contain_async(s),
                }
        }
        ExprIR::Update { target: inner, .. } | ExprIR::Delete(inner) => expr_contains_async(inner),
        ExprIR::Assign { target, value, .. } => {
            expr_contains_async(target) || expr_contains_async(value)
        }
        ExprIR::SuperCall(args) => args.iter().any(expr_contains_async),
        ExprIR::StringLit(_)
        | ExprIR::NumberLit(_)
        | ExprIR::BoolLit(_)
        | ExprIR::NullLit
        | ExprIR::Ident(_)
        | ExprIR::EventTargetValue
        | ExprIR::EventTargetChecked
        | ExprIR::EventKey
        | ExprIR::StopPropagation
        | ExprIR::Jsx(_)
        | ExprIR::NativeRust(_)
        | ExprIR::RegExpLit { .. }
        | ExprIR::ImportMeta
        | ExprIR::SuperMember(_)
        | ExprIR::Unsupported { .. } => false,
    }
}
