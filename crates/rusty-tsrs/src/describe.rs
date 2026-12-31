//! Converting raw tsrs `type_response` / `symbol_response` JSON payloads into `ResolvedType` and `SymbolInfo`.

use std::collections::{HashMap, HashSet};

use anyhow::{Result, anyhow};
use serde_json::{Value, json};
use tsrs_ast::SymbolFlags;
use tsrs_checker::IndexKind;

use crate::model::{
    ResolvedParameter, ResolvedProperty, ResolvedSignature, ResolvedType, SymbolInfo, SymbolKind,
    TypeKind, TypeSummary, default_type_format_flags,
};
use crate::{TsrsProject, json_u32, symbol_ref_cache_key, wire};

pub(crate) struct DescribeContext {
    /// Remaining node-expansion budget for one `ResolvedType` tree (hard memory/size bound).
    budget: usize,
    /// Types currently on the active recursion stack (for cycle-breaking).
    visiting: HashSet<u32>,
    max_depth: Option<usize>,
}

impl DescribeContext {
    pub(crate) fn with_budget(budget: usize) -> Self {
        Self {
            budget,
            visiting: HashSet::new(),
            max_depth: None,
        }
    }

    pub(crate) fn with_budget_and_depth(budget: usize, max_depth: usize) -> Self {
        Self {
            budget,
            visiting: HashSet::new(),
            max_depth: Some(max_depth),
        }
    }
}

fn type_name_from_symbol_resp(v: &Value) -> Option<String> {
    if !v.is_object() {
        return None;
    }
    v.get("name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

fn non_bundled_file(files: &[String]) -> Option<String> {
    files
        .iter()
        .find(|f| !f.starts_with("bundled://"))
        .or_else(|| files.first())
        .cloned()
}

impl TsrsProject {
    pub(crate) fn type_string(&self, type_id: u32) -> Result<String> {
        if type_id != 0
            && let Some(cached) = self.lock_caches().type_text_memo.get(&type_id) {
                return Ok(cached.clone());
            }
        let v = self.req_json(
            "typeToString",
            &self.make_params(&[
                ("type", json!(type_id)),
                ("flags", json!(default_type_format_flags())),
            ]),
        )?;
        let text = v.as_str().unwrap_or("").to_string();
        if type_id != 0 {
            let mut caches = self.lock_caches();
            if caches.type_text_memo.len() < 100_000 {
                caches.type_text_memo.insert(type_id, text.clone());
            }
        }
        Ok(text)
    }

    fn alias_symbol_resp(&self, type_id: u32) -> Value {
        self.req_json(
            "getAliasSymbolOfType",
            &self.make_params(&[("objectId", json!(type_id))]),
        )
        .unwrap_or(Value::Null)
    }

    fn symbol_of_type_resp(&self, type_id: u32) -> Value {
        self.req_json(
            "getSymbolOfType",
            &self.make_params(&[("objectId", json!(type_id))]),
        )
        .unwrap_or(Value::Null)
    }

    pub(crate) fn describe_type(
        &self,
        ctx: &mut DescribeContext,
        resp: &Value,
        depth: usize,
    ) -> Result<ResolvedType> {
        let type_id = json_u32(resp.get("id"));
        let flags = json_u32(resp.get("flags"));
        let kind = TypeKind::from_type_flags(flags);

        let is_cycle_or_cutoff = ctx.budget == 0
            || depth >= ctx.max_depth.unwrap_or(self.max_depth)
            || (type_id != 0 && ctx.visiting.contains(&type_id));
        if is_cycle_or_cutoff {
            let text = if type_id != 0 {
                self.type_string(type_id)
                    .unwrap_or_else(|_| format!("{kind:?}"))
            } else {
                format!("{kind:?}")
            };
            let alias_name = if type_id != 0 {
                type_name_from_symbol_resp(&self.alias_symbol_resp(type_id))
            } else {
                None
            };
            let mut shallow = ResolvedType::shallow(text, kind, flags, type_id);
            shallow.alias_name = alias_name;
            return Ok(shallow);
        }

        ctx.budget -= 1;
        if type_id != 0 {
            ctx.visiting.insert(type_id);
        }
        let built = self.describe_type_inner(ctx, resp, depth, type_id, flags, kind);
        if type_id != 0 {
            ctx.visiting.remove(&type_id);
        }
        built
    }

    fn describe_type_inner(
        &self,
        ctx: &mut DescribeContext,
        resp: &Value,
        depth: usize,
        type_id: u32,
        flags: u32,
        initial_kind: TypeKind,
    ) -> Result<ResolvedType> {
        let text = if type_id != 0 {
            self.type_string(type_id)?
        } else {
            String::new()
        };
        let alias_sym = if type_id != 0 {
            self.alias_symbol_resp(type_id)
        } else {
            Value::Null
        };
        let alias_name = type_name_from_symbol_resp(&alias_sym);
        let alias_files = wire::declaration_files_of_symbol(&alias_sym);

        let (symbol_name, sym_files) = if type_id != 0 {
            let s = self.symbol_of_type_resp(type_id);
            let name = type_name_from_symbol_resp(&s);
            let files = wire::declaration_files_of_symbol(&s);
            (name, files)
        } else {
            (None, Vec::new())
        };
        let declaration_file =
            non_bundled_file(&alias_files).or_else(|| non_bundled_file(&sym_files));
        let literal = resp.get("value").filter(|v| !v.is_null()).cloned();

        let mut kind = initial_kind;
        let mut properties = Vec::new();
        let mut element = None;
        let mut elements = Vec::new();
        let mut constituents = Vec::new();
        let mut signatures = Vec::new();
        let mut index_value_type = None;

        match initial_kind {
            TypeKind::Union => {
                let types_val = self.req_json(
                    "getTypesOfType",
                    &self.make_params(&[("objectId", json!(type_id))]),
                )?;
                if let Some(arr) = types_val.as_array() {
                    for c in arr {
                        constituents.push(self.describe_type(ctx, c, depth + 1)?);
                    }
                }
            }
            TypeKind::Intersection => {
                let types_val = self.req_json(
                    "getTypesOfType",
                    &self.make_params(&[("objectId", json!(type_id))]),
                )?;
                if let Some(arr) = types_val.as_array() {
                    for c in arr {
                        constituents.push(self.describe_type(ctx, c, depth + 1)?);
                    }
                }
                if type_id != 0 {
                    let (props, _) = self.expand_object_properties(ctx, type_id, depth)?;
                    properties = props;
                }
            }
            TypeKind::Object if type_id != 0 => {
                let is_array = self
                    .req_json(
                        "isArrayType",
                        &self.make_params(&[("type", json!(type_id))]),
                    )
                    .ok()
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                let is_tuple = resp
                    .get("isTupleType")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);

                if is_tuple {
                    kind = TypeKind::Tuple;
                    let args = self.req_json(
                        "getTypeArguments",
                        &self.make_params(&[("type", json!(type_id))]),
                    )?;
                    if let Some(arr) = args.as_array() {
                        for a in arr {
                            elements.push(self.describe_type(ctx, a, depth + 1)?);
                        }
                    }
                } else if is_array {
                    kind = TypeKind::Array;
                    let args = self.req_json(
                        "getTypeArguments",
                        &self.make_params(&[("type", json!(type_id))]),
                    )?;
                    if let Some(first) = args.as_array().and_then(|a| a.first()) {
                        element = Some(Box::new(self.describe_type(ctx, first, depth + 1)?));
                    }
                } else {
                    signatures = self.expand_call_signatures(ctx, type_id, depth)?;
                    let (props, idx_val) = self.expand_object_properties(ctx, type_id, depth)?;
                    properties = props;
                    index_value_type = idx_val;
                    if properties.is_empty() && !signatures.is_empty() {
                        kind = TypeKind::Function;
                    }
                }
            }
            _ => {}
        }

        Ok(ResolvedType {
            text,
            kind,
            flags,
            alias_name,
            symbol_name,
            declaration_file,
            literal,
            properties,
            element,
            elements,
            constituents,
            signatures,
            type_arguments: Vec::new(),
            index_value_type,
            expanded: true,
            tsrs_type_id: (type_id != 0).then_some(type_id),
        })
    }

    fn expand_object_properties(
        &self,
        ctx: &mut DescribeContext,
        type_id: u32,
        depth: usize,
    ) -> Result<(Vec<ResolvedProperty>, Option<Box<ResolvedType>>)> {
        let props_val = self.req_json(
            "getPropertiesOfType",
            &self.make_params(&[("type", json!(type_id))]),
        )?;
        let all_props = props_val.as_array().cloned().unwrap_or_default();
        let props: Vec<Value> = all_props
            .into_iter()
            .filter(|p| p.is_object())
            .take(self.max_properties)
            .collect();

        // One batchRequests round for all property types on this object type.
        let requests: Vec<Value> = props
            .iter()
            .map(|p| {
                let name = p.get("name").and_then(Value::as_str).unwrap_or("");
                json!({
                    "method": "getTypeOfPropertyOfType",
                    "params": self.make_params(&[
                        ("type", json!(type_id)),
                        ("name", json!(name)),
                    ]),
                })
            })
            .collect();
        let batch_results = self.batch_requests(&requests)?;

        let mut properties = Vec::with_capacity(props.len());
        for (p, item) in props.iter().zip(batch_results) {
            let name = p
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            if name.is_empty() {
                continue;
            }
            let ty_resp = match item.result {
                Ok(v) if !v.is_null() => Some(v),
                _ => None,
            };
            let ty_resp = match ty_resp {
                Some(v) => v,
                None => self.req_json(
                    "getTypeOfSymbol",
                    &self.make_params(&[("symbol", p["reference"].clone())]),
                )?,
            };
            if ty_resp.is_null() {
                continue;
            }
            let p_ty = self.describe_type(ctx, &ty_resp, depth + 1)?;
            let sym_optional = json_u32(p.get("flags")) & SymbolFlags::Optional.bits() != 0;
            let optional = sym_optional || p_ty.has_undefined();
            properties.push(ResolvedProperty {
                name,
                optional,
                ty: p_ty,
            });
        }

        // String index signature (for `Record<string, T>` style mapped types).
        let index_value_type = self
            .req_json(
                "getIndexInfoOfType",
                &self.make_params(&[
                    ("type", json!(type_id)),
                    ("kind", json!(IndexKind::String as i32)),
                ]),
            )
            .ok()
            .and_then(|info| info.get("valueType").cloned())
            .filter(|v| !v.is_null());

        let index_value_type = match index_value_type {
            Some(vt) => Some(Box::new(self.describe_type(ctx, &vt, depth + 1)?)),
            None => None,
        };

        Ok((properties, index_value_type))
    }

    fn expand_call_signatures(
        &self,
        ctx: &mut DescribeContext,
        type_id: u32,
        depth: usize,
    ) -> Result<Vec<ResolvedSignature>> {
        let sigs_val = self.req_json(
            "getSignaturesOfType",
            &self.make_params(&[("type", json!(type_id)), ("kind", json!(0))]),
        )?;
        let sigs: Vec<Value> = sigs_val
            .as_array()
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .take(self.max_signatures)
            .collect();
        if sigs.is_empty() {
            return Ok(Vec::new());
        }

        // First round: signature text, parameter list, and return type for every signature.
        let mut req1 = Vec::with_capacity(sigs.len() * 3);
        for sig in &sigs {
            let sig_id = sig.get("id").and_then(Value::as_u64).unwrap_or(0);
            req1.push(json!({
                "method": "signatureToString",
                "params": self.make_params(&[
                    ("signature", json!(sig_id)),
                    ("flags", json!(default_type_format_flags())),
                ]),
            }));
            req1.push(json!({
                "method": "getParametersOfSignature",
                "params": self.make_params(&[("objectId", json!(sig_id))]),
            }));
            req1.push(json!({
                "method": "getReturnTypeOfSignature",
                "params": self.make_params(&[("objectId", json!(sig_id))]),
            }));
        }
        let res1 = self.batch_requests(&req1)?;

        // Collect parameter symbols across all signatures for a second batched round.
        let mut sig_param_slices: Vec<Vec<Value>> = Vec::with_capacity(sigs.len());
        let mut param_reqs: Vec<Value> = Vec::new();

        for i in 0..sigs.len() {
            let params_arr = res1
                .get(3 * i + 1)
                .and_then(|r| r.result.as_ref().ok())
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let mut owned_params = Vec::with_capacity(params_arr.len());
            for p in params_arr {
                let p_ref = p.get("reference").cloned().unwrap_or(Value::Null);
                param_reqs.push(json!({
                    "method": "getTypeOfSymbol",
                    "params": self.make_params(&[("symbol", p_ref)]),
                }));
                let loc_handle = p
                    .get("declarations")
                    .and_then(Value::as_array)
                    .and_then(|a| a.first())
                    .and_then(Value::as_str)
                    .and_then(wire::to_request_node_handle);
                param_reqs.push(json!({
                    "method": "isOptionalParameter",
                    "params": self.make_params(&[(
                        "location",
                        json!(loc_handle.unwrap_or_default()),
                    )]),
                }));
                owned_params.push(p);
            }
            sig_param_slices.push(owned_params);
        }

        let res2 = if param_reqs.is_empty() {
            Vec::new()
        } else {
            self.batch_requests(&param_reqs)?
        };

        let mut out = Vec::with_capacity(sigs.len());
        let mut param_cursor = 0usize;
        for (i, params_list) in sig_param_slices.into_iter().enumerate() {
            let text = res1
                .get(3 * i)
                .and_then(|r| r.result.as_ref().ok())
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let mut parameters = Vec::with_capacity(params_list.len());
            for p in params_list {
                let name = p
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let ty_item = res2.get(2 * param_cursor);
                let opt_item = res2.get(2 * param_cursor + 1);
                param_cursor += 1;

                let ty_resp = match ty_item.and_then(|r| r.result.as_ref().ok()) {
                    Some(v) if !v.is_null() => Some(v.clone()),
                    _ => None,
                };
                let ty_resp = match ty_resp {
                    Some(v) => v,
                    None => continue,
                };
                let p_ty = self.describe_type(ctx, &ty_resp, depth + 1)?;
                let optional = opt_item
                    .and_then(|r| r.result.as_ref().ok())
                    .and_then(Value::as_bool)
                    .unwrap_or(p_ty.has_undefined());
                parameters.push(ResolvedParameter {
                    name,
                    optional: optional || p_ty.has_undefined(),
                    ty: p_ty,
                });
            }
            let rt_resp = res1
                .get(3 * i + 2)
                .and_then(|r| r.result.as_ref().ok())
                .cloned()
                .ok_or_else(|| anyhow!("missing return type response in batch"))?;
            let return_type = Box::new(self.describe_type(ctx, &rt_resp, depth + 1)?);
            out.push(ResolvedSignature {
                text,
                parameters,
                return_type,
            });
        }
        Ok(out)
    }

    pub(crate) fn describe_symbol_info(
        &self,
        ctx: &mut DescribeContext,
        sym_resp: &Value,
    ) -> Result<Option<SymbolInfo>> {
        self.describe_symbol_info_mode(ctx, sym_resp, true)
    }

    pub(crate) fn describe_symbol_info_mode(
        &self,
        ctx: &mut DescribeContext,
        sym_resp: &Value,
        expand_types: bool,
    ) -> Result<Option<SymbolInfo>> {
        let Some(reference) = sym_resp.get("reference").filter(|r| r.is_object()) else {
            return Ok(None);
        };
        let cache_key = format!(
            "{}:expand={}",
            symbol_ref_cache_key(reference),
            expand_types
        );
        if let Some(cached) = self.lock_caches().symbol_memo.get(&cache_key).cloned() {
            return Ok(cached);
        }

        let orig_name = sym_resp
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let orig_flags = json_u32(sym_resp.get("flags"));
        let is_import_alias = orig_flags & SymbolFlags::Alias.bits() != 0;

        let target_sym = if is_import_alias {
            let aliased = self.req_json(
                "getAliasedSymbol",
                &self.make_params(&[("symbol", reference.clone())]),
            )?;
            if aliased.is_object() {
                aliased
            } else {
                sym_resp.clone()
            }
        } else {
            sym_resp.clone()
        };

        let target_name = target_sym
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or(&orig_name)
            .to_string();
        let target_ref = target_sym
            .get("reference")
            .cloned()
            .unwrap_or_else(|| reference.clone());
        let target_flags = json_u32(target_sym.get("flags"));
        let kind = SymbolKind::from_symbol_flags(target_flags);

        let fq_name = self
            .req_json(
                "getFullyQualifiedName",
                &self.make_params(&[("symbol", target_ref.clone())]),
            )
            .ok()
            .and_then(|v| v.as_str().map(str::to_string))
            .filter(|s| !s.is_empty());

        let declaration_files = wire::declaration_files_of_symbol(&target_sym);

        let declared_type = if kind.is_type_symbol() {
            let dt = self.req_json(
                "getDeclaredTypeOfSymbol",
                &self.make_params(&[("symbol", target_ref.clone())]),
            )?;
            if dt.is_null() {
                None
            } else if expand_types {
                Some(self.describe_type(ctx, &dt, 0)?)
            } else {
                Some(self.shallow_type_root(&dt)?)
            }
        } else {
            None
        };

        let value_type = if target_flags & SymbolFlags::Value.bits() != 0 {
            let vt = self.req_json(
                "getTypeOfSymbol",
                &self.make_params(&[("symbol", target_ref.clone())]),
            )?;
            if vt.is_null() {
                None
            } else if expand_types {
                Some(self.describe_type(ctx, &vt, 0)?)
            } else {
                Some(self.shallow_type_root(&vt)?)
            }
        } else {
            None
        };

        if let Some(dt) = &declared_type
            && let Some(tid) = dt.tsrs_type_id
        {
            self.register_alias_declared_type(&target_name, tid, kind);
        }

        let aliased_name = if is_import_alias || target_name != orig_name {
            Some(target_name)
        } else {
            None
        };

        let info = SymbolInfo {
            name: orig_name,
            flags: target_flags,
            kind,
            is_import_alias,
            aliased_name,
            fully_qualified_name: fq_name,
            declaration_files,
            declared_type,
            value_type,
        };
        self.lock_caches()
            .symbol_memo
            .insert(cache_key, Some(info.clone()));
        Ok(Some(info))
    }

    /// Build a non-recursive `ResolvedType` root node (text, kind, flags, names, literal, type id)
    /// without expanding properties/signatures.
    fn shallow_type_root(&self, resp: &Value) -> Result<ResolvedType> {
        let type_id = json_u32(resp.get("id"));
        let flags = json_u32(resp.get("flags"));
        let mut kind = TypeKind::from_type_flags(flags);
        let text = if type_id != 0 {
            if let Some(cached) = self.lock_caches().summary_memo.get(&type_id) {
                cached.text.clone()
            } else {
                self.type_string(type_id)?
            }
        } else {
            String::new()
        };
        let alias_sym = if type_id != 0 {
            self.alias_symbol_resp(type_id)
        } else {
            Value::Null
        };
        let alias_name = type_name_from_symbol_resp(&alias_sym);
        let alias_files = wire::declaration_files_of_symbol(&alias_sym);
        let (symbol_name, sym_files) = if type_id != 0 {
            let s = self.symbol_of_type_resp(type_id);
            (
                type_name_from_symbol_resp(&s),
                wire::declaration_files_of_symbol(&s),
            )
        } else {
            (None, Vec::new())
        };
        if kind == TypeKind::Object {
            if resp
                .get("isTupleType")
                .and_then(Value::as_bool)
                .unwrap_or(false)
            {
                kind = TypeKind::Tuple;
            } else if symbol_name.as_deref() == Some("Array") {
                kind = TypeKind::Array;
            }
        }
        Ok(ResolvedType {
            text,
            kind,
            flags,
            alias_name,
            symbol_name,
            declaration_file: non_bundled_file(&alias_files)
                .or_else(|| non_bundled_file(&sym_files)),
            literal: resp.get("value").filter(|v| !v.is_null()).cloned(),
            properties: Vec::new(),
            element: None,
            elements: Vec::new(),
            constituents: Vec::new(),
            signatures: Vec::new(),
            type_arguments: Vec::new(),
            index_value_type: None,
            expanded: false,
            tsrs_type_id: (type_id != 0).then_some(type_id),
        })
    }
}

/// Build `TypeSummary` for a list of `type_response` values, batching all uncached `typeToString` and
/// symbol name lookups into one `batchRequests` round.
pub(crate) fn summarize_types(project: &TsrsProject, resps: &[Value]) -> Result<Vec<TypeSummary>> {
    let mut needed_ids: Vec<u32> = Vec::new();
    {
        let caches = project.lock_caches();
        let mut seen = HashSet::new();
        for r in resps {
            let id = json_u32(r.get("id"));
            if id != 0 && !caches.summary_memo.contains_key(&id) && seen.insert(id) {
                needed_ids.push(id);
            }
        }
    }

    if !needed_ids.is_empty() {
        let mut reqs = Vec::with_capacity(needed_ids.len() * 3);
        for &id in &needed_ids {
            reqs.push(json!({
                "method": "typeToString",
                "params": project.make_params(&[
                    ("type", json!(id)),
                    ("flags", json!(default_type_format_flags())),
                ]),
            }));
            reqs.push(json!({
                "method": "getAliasSymbolOfType",
                "params": project.make_params(&[("objectId", json!(id))]),
            }));
            reqs.push(json!({
                "method": "getSymbolOfType",
                "params": project.make_params(&[("objectId", json!(id))]),
            }));
        }
        let results = project.batch_requests(&reqs)?;

        let mut flags_by_id: HashMap<u32, u32> = HashMap::new();
        for r in resps {
            let id = json_u32(r.get("id"));
            flags_by_id
                .entry(id)
                .or_insert_with(|| json_u32(r.get("flags")));
        }
        let mut is_tuple_by_id: HashMap<u32, bool> = HashMap::new();
        for r in resps {
            let id = json_u32(r.get("id"));
            is_tuple_by_id.entry(id).or_insert_with(|| {
                r.get("isTupleType")
                    .and_then(Value::as_bool)
                    .unwrap_or(false)
            });
        }

        let mut caches = project.lock_caches();
        for (i, &id) in needed_ids.iter().enumerate() {
            let text = results
                .get(3 * i)
                .and_then(|r| r.result.as_ref().ok())
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let alias_name = results
                .get(3 * i + 1)
                .and_then(|r| r.result.as_ref().ok())
                .and_then(type_name_from_symbol_resp);
            let symbol_name = results
                .get(3 * i + 2)
                .and_then(|r| r.result.as_ref().ok())
                .and_then(type_name_from_symbol_resp);
            let flags = flags_by_id.get(&id).copied().unwrap_or(0);
            let mut kind = TypeKind::from_type_flags(flags);
            if kind == TypeKind::Object {
                if is_tuple_by_id.get(&id).copied().unwrap_or(false) {
                    kind = TypeKind::Tuple;
                } else if symbol_name.as_deref() == Some("Array") {
                    kind = TypeKind::Array;
                }
            }
            caches.summary_memo.insert(
                id,
                TypeSummary {
                    text,
                    flags,
                    kind,
                    alias_name,
                    symbol_name,
                },
            );
        }
    }

    let caches = project.lock_caches();
    let mut out = Vec::with_capacity(resps.len());
    for r in resps {
        let id = json_u32(r.get("id"));
        if let Some(hit) = caches.summary_memo.get(&id) {
            out.push(hit.clone());
        } else {
            let flags = json_u32(r.get("flags"));
            out.push(TypeSummary {
                text: String::new(),
                flags,
                kind: TypeKind::from_type_flags(flags),
                alias_name: None,
                symbol_name: None,
            });
        }
    }
    Ok(out)
}
