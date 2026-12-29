use std::collections::HashMap;

use oxc_ast::ast::{
    Argument, ArrayExpressionElement, AssignmentOperator, AssignmentTarget, BinaryOperator,
    BindingPatternKind, CallExpression, ChainElement, Expression, LogicalOperator,
    ObjectPropertyKind, SimpleAssignmentTarget, Statement, UnaryOperator, UpdateOperator,
    VariableDeclarationKind,
};
use oxc_span::GetSpan;
use rusty_ir::{
    ArrowBody, AssignOp, BinaryOp, Diagnostic, ExprIR, ObjectFieldIR, OptionalChainOp, ParamIR,
    SpreadItem, StmtIR, TemplatePart, TypeIR, UnaryOp,
};

use crate::lower_types::{
    binding_ident_name, binding_pattern_type, lower_ts_type, property_key_name,
};
use crate::parser::SourceFile;

/// Context for lowering expressions and statements within a single source file.
pub struct ExprLowerer<'a, 'b> {
    pub source_file: &'a SourceFile<'a>,
    pub diagnostics: &'b mut Vec<Diagnostic>,
    shader_imports: Option<&'b HashMap<String, String>>,
    keydown_param: Option<String>,
}

impl<'a, 'b> ExprLowerer<'a, 'b> {
    pub fn new(source_file: &'a SourceFile<'a>, diagnostics: &'b mut Vec<Diagnostic>) -> Self {
        Self {
            source_file,
            diagnostics,
            shader_imports: None,
            keydown_param: None,
        }
    }

    /// Attach imported WGSL shader identifier mappings (`local_ident -> SHADER_CONST`).
    pub fn with_shader_imports(mut self, imports: &'b HashMap<String, String>) -> Self {
        self.shader_imports = Some(imports);
        self
    }

    /// Recognize `<param>.key` as `ExprIR::EventTargetValue` while lowering an `onKeyDown` handler.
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
                    let lowered = self.lower_stmts(&body.statements);
                    local_fns.insert(id.name.to_string(), lowered);
                }
            }
            Statement::VariableDeclaration(decl) => {
                let mutable = matches!(
                    decl.kind,
                    VariableDeclarationKind::Let | VariableDeclarationKind::Var
                );
                for declarator in &decl.declarations {
                    let Some(name) = binding_ident_name(&declarator.id) else {
                        continue;
                    };
                    let mut ty = binding_pattern_type(&declarator.id);
                    let type_hint = ty.as_ref().and_then(named_type_hint);

                    let init = match &declarator.init {
                        Some(expr) => {
                            if ty.is_none()
                                && let Some(asserted_ty) = extract_as_assertion_type(expr)
                            {
                                ty = Some(asserted_ty);
                            }
                            self.lower_expr_with_hint(expr, type_hint.as_deref())
                        }
                        None => ExprIR::NullLit,
                    };

                    out.push(StmtIR::Let {
                        name,
                        ty,
                        init,
                        mutable,
                    });
                }
            }
            Statement::ExpressionStatement(expr_stmt) => {
                if is_prevent_default_call(&expr_stmt.expression) {
                    out.push(StmtIR::PreventDefault);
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
                        let op = match assign.operator {
                            AssignmentOperator::Assign => AssignOp::Assign,
                            AssignmentOperator::Addition => AssignOp::AddAssign,
                            AssignmentOperator::Subtraction => AssignOp::SubAssign,
                            AssignmentOperator::Multiplication => AssignOp::MulAssign,
                            AssignmentOperator::Division => AssignOp::DivAssign,
                            AssignmentOperator::Remainder => AssignOp::ModAssign,
                            _ => AssignOp::Assign,
                        };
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
                out.push(StmtIR::TryCatch {
                    try_body,
                    catch_param,
                    catch_body,
                });
                if let Some(finalizer) = &try_stmt.finalizer {
                    out.extend(self.lower_stmts(&finalizer.body));
                }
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
            Expression::BigIntLiteral(n) => {
                let parsed = n.raw.parse::<f64>().unwrap_or(0.0);
                ExprIR::NumberLit(parsed)
            }
            Expression::Identifier(id) => {
                if id.name == "undefined" {
                    return ExprIR::NullLit;
                }
                if is_browser_api_root(id.name.as_str()) {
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
                ExprIR::Ident(id.name.to_string())
            }
            Expression::StaticMemberExpression(member) => {
                if is_event_target_value(member) || self.is_keydown_event_key(member) {
                    return ExprIR::EventTargetValue;
                }
                if let Some(api_name) = match_browser_api_expr(expr) {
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
                if let Some(api_name) = match_browser_api_expr(expr) {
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
                let op = match bin.operator {
                    BinaryOperator::Addition => BinaryOp::Add,
                    BinaryOperator::Subtraction => BinaryOp::Sub,
                    BinaryOperator::Multiplication => BinaryOp::Mul,
                    BinaryOperator::Division => BinaryOp::Div,
                    BinaryOperator::Remainder => BinaryOp::Mod,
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
                UnaryOperator::Typeof => ExprIR::Unary {
                    op: UnaryOp::TypeOf,
                    operand: Box::new(self.lower_expr(&un.argument)),
                },
                _ => ExprIR::Unsupported {
                    source: self.source_file.slice_span(un.span).to_string(),
                    reason: format!("unsupported unary operator {:?}", un.operator),
                },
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
                let mut fields = Vec::new();
                for prop in &obj.properties {
                    match prop {
                        ObjectPropertyKind::SpreadProperty(s) => {
                            if spread.is_none() {
                                spread = Some(Box::new(self.lower_expr(&s.argument)));
                            }
                        }
                        ObjectPropertyKind::ObjectProperty(p) => {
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
                    fields,
                }
            }
            Expression::ArrowFunctionExpression(arrow) => {
                let params = lower_formal_params(&arrow.params.items);
                let body = if arrow.expression
                    && let Some(Statement::ExpressionStatement(stmt)) =
                        arrow.body.statements.first()
                {
                    ArrowBody::Expr(Box::new(self.lower_expr(&stmt.expression)))
                } else {
                    ArrowBody::Block(self.lower_stmts(&arrow.body.statements))
                };
                ExprIR::ArrowFn {
                    params,
                    body,
                    is_async: arrow.r#async,
                }
            }
            Expression::FunctionExpression(func) => {
                let params = lower_formal_params(&func.params.items);
                let body = func
                    .body
                    .as_ref()
                    .map(|b| self.lower_stmts(&b.statements))
                    .unwrap_or_default();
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
                let callee = Box::new(self.lower_expr(&new_expr.callee));
                let args = self.lower_arguments(&new_expr.arguments);
                ExprIR::Call { callee, args }
            }
            Expression::AssignmentExpression(assign) => {
                let source = self.source_file.slice_span(assign.span).to_string();
                ExprIR::Unsupported {
                    source,
                    reason: "assignment expression inside value position".to_string(),
                }
            }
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

        if let Some(api_name) = match_browser_api_expr(callee) {
            return self.emit_browser_api_warning(call.span, &api_name, "browser-only API call");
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
            body,
        }
    }

    fn lower_arguments(&mut self, args: &[Argument<'a>]) -> Vec<ExprIR> {
        args.iter()
            .filter_map(|arg| match arg {
                Argument::SpreadElement(s) => Some(self.lower_expr(&s.argument)),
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
        Expression::TSAsExpression(t) => Some(lower_ts_type(&t.type_annotation)),
        Expression::TSTypeAssertion(t) => Some(lower_ts_type(&t.type_annotation)),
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

/// Lower formal parameters from a function or arrow expression into `ParamIR` values.
pub fn lower_formal_params(params: &[oxc_ast::ast::FormalParameter<'_>]) -> Vec<ParamIR> {
    params
        .iter()
        .enumerate()
        .map(|(idx, param)| {
            let name = match &param.pattern.kind {
                BindingPatternKind::BindingIdentifier(id) => id.name.to_string(),
                BindingPatternKind::AssignmentPattern(a) => {
                    binding_ident_name(&a.left).unwrap_or_else(|| format!("arg{idx}"))
                }
                _ => format!("arg{idx}"),
            };
            let ty = binding_pattern_type(&param.pattern);
            ParamIR { name, ty }
        })
        .collect()
}

fn is_prevent_default_call(expr: &Expression<'_>) -> bool {
    if let Expression::CallExpression(call) = unwrap_expr(expr)
        && let Expression::StaticMemberExpression(member) = unwrap_expr(&call.callee)
    {
        return member.property.name == "preventDefault";
    }
    false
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
    matches!(
        ident,
        "localStorage" | "sessionStorage" | "document" | "navigator"
    )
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
                "window.localStorage"
                    | "window.sessionStorage"
                    | "localStorage"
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
        ["window", "localStorage", ..] => Some("window.localStorage".to_string()),
        ["window", "sessionStorage", ..] => Some("window.sessionStorage".to_string()),
        ["localStorage", ..] => Some("localStorage".to_string()),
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
        StmtIR::TryCatch {
            try_body,
            catch_body,
            ..
        } => stmts_contain_async(try_body) || stmts_contain_async(catch_body),
        StmtIR::Return(None) | StmtIR::PreventDefault | StmtIR::NativeRust(_) => false,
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
        ExprIR::ObjectLit { spread, fields, .. } => {
            spread.as_deref().is_some_and(expr_contains_async)
                || fields.iter().any(|f| expr_contains_async(&f.value))
        }
        ExprIR::Call { callee, args } => {
            expr_contains_async(callee) || args.iter().any(expr_contains_async)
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
        ExprIR::StringLit(_)
        | ExprIR::NumberLit(_)
        | ExprIR::BoolLit(_)
        | ExprIR::NullLit
        | ExprIR::Ident(_)
        | ExprIR::EventTargetValue
        | ExprIR::NativeRust(_)
        | ExprIR::Unsupported { .. } => false,
    }
}
