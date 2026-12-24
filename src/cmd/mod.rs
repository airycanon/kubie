use std::io::{self, IsTerminal};

use anyhow::{Context, Result, bail};
use yaml_serde::Value;

use crate::kubeconfig::{self, Installed};
use crate::kubectl;
use crate::selector::{self, SelectItem, SelectOptions};
use crate::settings::Fzf;
use crate::state::State;
use crate::vars;

pub mod context;
pub mod default;
pub mod delete;
pub mod edit;
pub mod export;
pub mod import;
pub mod info;
pub mod lint;
pub mod meta;
pub mod namespace;
#[cfg(feature = "update")]
pub mod update;

pub enum SelectResult {
    Cancelled,
    Listed,
    Selected(String),
}

fn format_server(raw: Option<&str>) -> String {
    let Some(server) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return "-".to_string();
    };
    server
        .strip_prefix("https://")
        .unwrap_or(server)
        .trim_end_matches('/')
        .to_string()
}

fn current_active_context_and_ns() -> (Option<String>, Option<String>) {
    if !vars::is_kubie_active() {
        return (None, None);
    }
    let Ok(cfg) = kubeconfig::get_current_config() else {
        return (None, None);
    };
    let Some(ctx) = cfg.contexts.first() else {
        return (None, None);
    };
    (Some(ctx.name.clone()), ctx.context.namespace.clone())
}

pub fn select_or_list_context(fzf: &Fzf, installed: &mut Installed) -> Result<SelectResult> {
    installed.contexts.sort_by(|a, b| a.item.name.cmp(&b.item.name));

    if installed.contexts.is_empty() {
        bail!("No contexts found");
    }
    if installed.contexts.len() == 1 {
        return Ok(SelectResult::Selected(installed.contexts[0].item.name.clone()));
    }

    if io::stdout().is_terminal() {
        let state = State::load().unwrap_or_default();
        let (active_ctx, _) = current_active_context_and_ns();

        let items: Vec<SelectItem> = installed
            .contexts
            .iter()
            .map(|ctx_src| {
                let name = &ctx_src.item.name;
                let server = installed
                    .find_cluster_by_name(&ctx_src.item.context.cluster, &ctx_src.source)
                    .and_then(|c| c.item.cluster.get("server"))
                    .and_then(Value::as_str);
                let namespace = state
                    .namespace_history
                    .get(name)
                    .and_then(|ns| ns.as_deref())
                    .or(ctx_src.item.context.namespace.as_deref())
                    .unwrap_or("-");

                SelectItem {
                    value: name.clone(),
                    columns: vec![name.clone(), format_server(server), namespace.to_string()],
                    active: active_ctx.as_deref() == Some(name.as_str()),
                }
            })
            .collect();

        let options = SelectOptions {
            headers: &["CONTEXT", "SERVER", "NAMESPACE"],
            searchable_columns: &[0, 1],
            fzf,
        };
        match selector::select(&options, items)? {
            Some(name) => Ok(SelectResult::Selected(name)),
            None => Ok(SelectResult::Cancelled),
        }
    } else {
        for c in &installed.contexts {
            println!("{}", c.item.name);
        }
        Ok(SelectResult::Listed)
    }
}

pub fn select_or_list_namespace(fzf: &Fzf, namespaces: Option<Vec<String>>) -> Result<SelectResult> {
    let mut namespaces = match namespaces {
        Some(ns) => ns,
        None => kubectl::get_namespaces(None).context("Could not get namespaces")?,
    };

    namespaces.sort();

    if namespaces.is_empty() {
        bail!("No namespaces found");
    }

    if io::stdout().is_terminal() {
        let (_, active_ns) = current_active_context_and_ns();
        let items: Vec<SelectItem> = namespaces
            .into_iter()
            .map(|ns| {
                let active = active_ns.as_deref() == Some(ns.as_str());
                SelectItem {
                    value: ns.clone(),
                    columns: vec![ns],
                    active,
                }
            })
            .collect();

        let options = SelectOptions {
            headers: &["NAMESPACE"],
            searchable_columns: &[0],
            fzf,
        };
        match selector::select(&options, items)? {
            Some(name) => Ok(SelectResult::Selected(name)),
            None => Ok(SelectResult::Cancelled),
        }
    } else {
        for n in namespaces {
            println!("{n}");
        }
        Ok(SelectResult::Listed)
    }
}
