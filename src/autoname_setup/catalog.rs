use crate::index::Kind;
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use serde_json::Value;
use std::{
    io::Write,
    process::{Command, Stdio},
    time::Duration,
};

#[derive(Default, Deserialize)]
pub struct Model {
    #[serde(alias = "value")]
    pub id: String,
    #[serde(default, rename = "supportedEffortLevels")]
    pub efforts: Vec<String>,
    #[serde(default, rename = "displayName")]
    pub name: String,
}

pub fn has_effort_picker(kind: Kind) -> bool {
    matches!(
        kind,
        Kind::Claude | Kind::Codex | Kind::Agy | Kind::Fx | Kind::Devin
    )
}

pub fn load(kind: Kind) -> Result<Vec<Model>> {
    let models = match kind {
        Kind::Codex => crate::quota::codex::models()?
            .into_iter()
            .map(|v| {
                let mut model = Model {
                    id: v["model"]
                        .as_str()
                        .context("missing Codex model ID")?
                        .into(),
                    name: v["displayName"]
                        .as_str()
                        .context("missing Codex model name")?
                        .into(),
                    efforts: Vec::new(),
                };
                for level in v["supportedReasoningEfforts"]
                    .as_array()
                    .context("missing Codex effort levels")?
                {
                    model.efforts.push(
                        level["reasoningEffort"]
                            .as_str()
                            .context("invalid Codex effort")?
                            .into(),
                    );
                }
                Ok(model)
            })
            .collect::<Result<Vec<_>>>()?,
        Kind::Claude => {
            let initialize = serde_json::json!({"type":"control_request","request_id":"catalog","request":{"subtype":"initialize"}});
            let output = run(
                "claude",
                &[
                    "-p",
                    "--input-format",
                    "stream-json",
                    "--output-format",
                    "stream-json",
                    "--verbose",
                    "--no-session-persistence",
                ],
                Some(format!("{initialize}\n").as_bytes()),
            )?;
            let mut catalog = None;
            for line in output.lines() {
                let msg: Value = serde_json::from_str(line)?;
                if msg.pointer("/response/request_id").and_then(Value::as_str) == Some("catalog") {
                    catalog = Some(serde_json::from_value::<Vec<Model>>(
                        msg.pointer("/response/response/models")
                            .context("Claude returned no models")?
                            .clone(),
                    )?);
                    break;
                }
            }
            catalog
                .context("Claude did not return a model catalog")?
                .into_iter()
                .filter(|m| m.id != "default")
                .collect()
        }
        Kind::Agy => agy_models(&run("agy", &["models"], None)?)?,
        Kind::Grok => grok_models(&run("grok", &["models"], None)?)?,
        Kind::Pi => pi_models(&run("pi", &["--list-models"], None)?)?,
        Kind::Opencode => opencode_models(&run("opencode", &["models"], None)?)?,
        Kind::Fx => fx_models(&run("fx", &["models", "--json"], None)?)?,
        Kind::Devin => devin_models(&run(
            "devin",
            &["models", "list", "--format", "json"],
            None,
        )?)?,
    };
    ensure!(!models.is_empty(), "{} returned no models", kind.as_str());
    Ok(models)
}

impl Model {
    fn from_id(id: &str) -> Self {
        Self {
            id: id.into(),
            name: id.into(),
            ..Self::default()
        }
    }
}

fn fx_models(output: &str) -> Result<Vec<Model>> {
    #[derive(Deserialize)]
    struct Catalog {
        kind: String,
        models: Vec<FxModel>,
    }
    #[derive(Deserialize)]
    struct FxModel {
        id: String,
        /// Some providers, such as a Codex subscription, list only IDs.
        name: Option<String>,
        #[serde(default)]
        efforts: Vec<String>,
    }
    let catalog: Catalog = serde_json::from_str(output).context("parsing fx models")?;
    ensure!(
        catalog.kind == "models",
        "unexpected fx models kind {:?}",
        catalog.kind
    );
    Ok(catalog
        .models
        .into_iter()
        .map(|m| Model {
            name: m.name.unwrap_or_else(|| m.id.clone()),
            id: m.id,
            efforts: m.efforts,
        })
        .collect())
}

fn devin_models(output: &str) -> Result<Vec<Model>> {
    #[derive(Deserialize)]
    struct Catalog {
        families: Vec<Family>,
    }
    #[derive(Deserialize)]
    struct Family {
        family_label: String,
        variants: Vec<Variant>,
    }
    #[derive(Deserialize)]
    struct Variant {
        model_uid: String,
        label: String,
    }
    let catalog: Catalog = serde_json::from_str(output).context("parsing Devin models")?;
    Ok(group_efforts(catalog.families.into_iter().flat_map(
        |family| {
            family
                .variants
                .into_iter()
                .map(move |v| (v.model_uid, v.label, family.family_label.clone()))
        },
    )))
}

fn grok_models(output: &str) -> Result<Vec<Model>> {
    let mut rows = output.lines();
    rows.find(|row| *row == "Available models:")
        .context("missing Grok model list")?;
    rows.map(str::trim)
        .filter(|row| !row.is_empty())
        .map(|row| {
            let id = row
                .strip_prefix("- ")
                .or_else(|| row.strip_prefix("* ")?.strip_suffix(" (default)"))
                .filter(|id| !id.is_empty())
                .context("unexpected Grok model entry")?;
            Ok(Model::from_id(id))
        })
        .collect()
}

fn pi_models(output: &str) -> Result<Vec<Model>> {
    let mut rows = output.lines().filter(|row| !row.trim().is_empty());
    let header = rows.next().context("Pi returned no models")?;
    let mut columns = header.split_whitespace();
    ensure!(
        columns.next() == Some("provider") && columns.next() == Some("model"),
        "Pi did not return a model table. Check configured providers."
    );
    rows.map(|row| {
        let mut columns = row.split_whitespace();
        let provider = columns.next().context("missing Pi provider")?;
        let id = columns.next().context("missing Pi model ID")?;
        Ok(Model::from_id(&format!("{provider}/{id}")))
    })
    .collect()
}

fn opencode_models(output: &str) -> Result<Vec<Model>> {
    output
        .lines()
        .map(str::trim)
        .filter(|row| !row.is_empty())
        .map(|id| {
            ensure!(
                id.split_once('/')
                    .is_some_and(|(provider, model)| !provider.is_empty() && !model.is_empty())
                    && !id.contains(char::is_whitespace),
                "unexpected OpenCode model entry"
            );
            Ok(Model::from_id(id))
        })
        .collect()
}

fn agy_models(output: &str) -> Result<Vec<Model>> {
    let rows = output
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| {
            let (slug, label) = line
                .trim()
                .split_once(char::is_whitespace)
                .context("unexpected agy models output")?;
            let label = label.trim();
            let base = label.rsplit_once(" (").map_or(label, |(base, _)| base);
            Ok((slug.into(), label.into(), base.into()))
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(group_efforts(rows))
}

/// Joins `<model>-<effort>` IDs into one model per base ID. Rows are ID, label and the
/// label to use for a model with effort levels.
fn group_efforts(rows: impl IntoIterator<Item = (String, String, String)>) -> Vec<Model> {
    let mut models: Vec<Model> = Vec::new();
    for (slug, label, base) in rows {
        let variant = slug
            .rsplit_once('-')
            .filter(|(_, level)| matches!(*level, "low" | "medium" | "high" | "xhigh" | "max"));
        let id = variant.map_or(slug.as_str(), |(id, _)| id);
        let idx = models.iter().position(|m| m.id == id).unwrap_or_else(|| {
            models.push(Model {
                id: id.into(),
                name: label,
                ..Default::default()
            });
            models.len() - 1
        });
        if let Some((_, level)) = variant {
            models[idx].efforts.push(level.into());
            models[idx].name = base;
        }
    }
    for model in &mut models {
        model.efforts.sort_by_key(|level| {
            ["low", "medium", "high", "xhigh", "max"]
                .iter()
                .position(|&name| name == level)
        });
    }
    models
}

fn run(bin: &str, args: &[&str], input: Option<&[u8]>) -> Result<String> {
    use crate::quota::fetch::{group, wait_output};
    let mut child = group(&mut Command::new(bin))
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .with_context(|| format!("starting {bin}"))?;
    let mut stdin = child.stdin.take().unwrap();
    if let Some(data) = input
        && let Err(error) = stdin.write_all(data)
    {
        crate::quota::fetch::stop(&mut child);
        return Err(error.into());
    }
    drop(stdin);
    let (status, bytes) =
        wait_output(child, Duration::from_secs(15), 4 << 20).map_err(anyhow::Error::msg)?;
    ensure!(
        status == Some(0),
        "{bin} model lookup failed. Check your CLI sign-in."
    );
    Ok(String::from_utf8(bytes)?)
}
