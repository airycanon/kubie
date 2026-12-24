use std::collections::HashSet;
use std::env;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use anyhow::{anyhow, bail, Context as _, Result};
use serde_yaml::Value;

use crate::cmd::meta::ImportCommand;
use crate::ioutil;
use crate::kubeconfig::{self, Installed, KubeConfig};
use crate::settings::{self, Settings};

pub fn import(settings: &Settings, cmd: ImportCommand) -> Result<()> {
    let (source, base_dir) = read_source(&cmd.file)?;
    let target_dir = Settings::kubie_configs_dir();
    let entries = ImportEntry::split_from(&source, base_dir.as_deref(), &target_dir, cmd.name.as_deref())?;
    let installed = kubeconfig::load(settings.get_kube_configs_paths()?)?;

    ImportEntry::write_all(&entries, &installed, cmd.force)
}

fn read_source(file: &str) -> Result<(KubeConfig, Option<PathBuf>)> {
    if file == "-" {
        let config = serde_yaml::from_reader(io::stdin().lock()).context("Could not parse kubeconfig from stdin")?;
        return Ok((config, env::current_dir().ok()));
    }

    let path = PathBuf::from(settings::expanduser(file));
    let canonical = fs::canonicalize(&path).unwrap_or(path);
    let config =
        ioutil::read_yaml(&canonical).with_context(|| format!("Could not read kubeconfig {}", canonical.display()))?;
    Ok((config, canonical.parent().map(Path::to_path_buf)))
}

struct ImportEntry {
    name: String,
    path: PathBuf,
    config: KubeConfig,
}

impl ImportEntry {
    fn split_from(
        source: &KubeConfig,
        base_dir: Option<&Path>,
        target_dir: &Path,
        rename: Option<&str>,
    ) -> Result<Vec<Self>> {
        if source.contexts.is_empty() {
            bail!("Source kubeconfig does not contain any contexts.");
        }
        if let Some(name) = rename {
            if name.trim().is_empty() || name == "-" {
                bail!("Invalid context name '{name}'.");
            }
            if source.contexts.len() > 1 {
                bail!("Cannot specify a custom name for a kubeconfig with multiple contexts.");
            }
        }

        let mut seen_names = HashSet::new();
        let mut seen_paths = HashSet::new();
        let mut entries = Vec::with_capacity(source.contexts.len());

        for ctx in &source.contexts {
            let name = rename.unwrap_or(&ctx.name).to_string();
            if !seen_names.insert(name.clone()) {
                bail!("Duplicate context name '{name}' in source kubeconfig.");
            }

            let mut cluster = source
                .clusters
                .iter()
                .find(|c| c.name == ctx.context.cluster)
                .cloned()
                .ok_or_else(|| anyhow!("Cluster '{}' not found for context '{}'", ctx.context.cluster, ctx.name))?;

            let mut user = source
                .users
                .iter()
                .find(|u| u.name == ctx.context.user)
                .cloned()
                .ok_or_else(|| anyhow!("User '{}' not found for context '{}'", ctx.context.user, ctx.name))?;

            if let Some(dir) = base_dir {
                Installed::make_path_absolute(&mut cluster.cluster, "certificate-authority", dir);
                Installed::make_path_absolute(&mut user.user, "client-certificate", dir);
                Installed::make_path_absolute(&mut user.user, "client-key", dir);
                Installed::make_path_absolute(&mut user.user, "tokenFile", dir);
            }

            let path = target_dir.join(Self::filename(&name)?);
            if !seen_paths.insert(path.clone()) {
                bail!("Multiple contexts map to the same filename '{}'.", path.display());
            }

            let mut named_ctx = ctx.clone();
            named_ctx.name = name.clone();

            let mut others = source.others.clone();
            others
                .entry("apiVersion".into())
                .or_insert_with(|| Value::String("v1".into()));
            others
                .entry("kind".into())
                .or_insert_with(|| Value::String("Config".into()));

            entries.push(Self {
                name: name.clone(),
                path,
                config: KubeConfig {
                    clusters: vec![cluster],
                    users: vec![user],
                    contexts: vec![named_ctx],
                    current_context: Some(name),
                    others,
                },
            });
        }

        Ok(entries)
    }

    fn filename(context_name: &str) -> Result<String> {
        let sanitized: String = context_name
            .chars()
            .map(|c| {
                if c.is_alphanumeric() || matches!(c, '-' | '_' | '.' | '@') {
                    c
                } else {
                    '-'
                }
            })
            .collect();

        let trimmed = sanitized.trim_start_matches('.');
        if trimmed.is_empty() || trimmed.chars().all(|c| c == '-' || c == '.') {
            bail!("Cannot derive a valid filename from context name '{context_name}'.");
        }
        if trimmed.ends_with(".yaml") {
            Ok(trimmed.to_string())
        } else {
            Ok(format!("{trimmed}.yaml"))
        }
    }

    fn write_all(entries: &[Self], installed: &Installed, force: bool) -> Result<()> {
        if !force {
            for entry in entries {
                if let Some(existing) = installed.find_context_by_name(&entry.name) {
                    bail!(
                        "Context '{}' already exists in {}. Use --force to overwrite or specify a different name.",
                        entry.name,
                        existing.source.display()
                    );
                }
                if entry.path.exists() {
                    bail!(
                        "Target file {} already exists. Use --force to overwrite or specify a different name.",
                        entry.path.display()
                    );
                }
            }
        }

        for entry in entries {
            entry
                .config
                .write_to_file(&entry.path)
                .with_context(|| format!("Could not write kubeconfig to {}", entry.path.display()))?;
            println!("Imported context '{}' to {}", entry.name, entry.path.display());

            if force {
                for existing in installed.contexts.iter().filter(|s| s.item.name == entry.name) {
                    if existing.source.as_path() != entry.path.as_path() {
                        eprintln!(
                            "Warning: context '{}' also exists in {}.",
                            entry.name,
                            existing.source.display()
                        );
                    }
                }
            }
        }

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use tempfile::TempDir;

    use super::*;
    use crate::settings::Configs;

    fn sample_multi() -> KubeConfig {
        serde_yaml::from_str(
            r#"
apiVersion: v1
kind: Config
clusters:
  - name: c-dev
    cluster:
      server: https://10.0.0.1:6443
      certificate-authority: certs/ca.crt
  - name: c-prod
    cluster:
      server: https://10.0.0.2:6443
users:
  - name: u-dev
    user:
      client-key: /abs/client.key
  - name: u-prod
    user:
      token: prod-token
contexts:
  - name: dev
    context:
      cluster: c-dev
      user: u-dev
      namespace: dev-ns
  - name: prod
    context:
      cluster: c-prod
      user: u-prod
"#,
        )
        .unwrap()
    }

    fn empty_installed() -> Installed {
        Installed {
            clusters: vec![],
            users: vec![],
            contexts: vec![],
        }
    }

    #[test]
    fn test_filename_sanitization() {
        assert_eq!(ImportEntry::filename("prod").unwrap(), "prod.yaml");
        assert_eq!(
            ImportEntry::filename("arn:aws:eks:us-east-1:123:cluster/my-cluster").unwrap(),
            "arn-aws-eks-us-east-1-123-cluster-my-cluster.yaml"
        );
        assert_eq!(ImportEntry::filename(".hidden").unwrap(), "hidden.yaml");
        assert!(ImportEntry::filename("///").is_err());
    }

    #[test]
    fn test_split_rename_and_relative_paths() {
        let tmp = TempDir::new().unwrap();
        let src_dir = tmp.path().join("downloads");
        let target_dir = tmp.path().join("kubie");

        let mut single = sample_multi();
        single.contexts.truncate(1);
        let entries = ImportEntry::split_from(&single, Some(&src_dir), &target_dir, Some("my-dev")).unwrap();
        ImportEntry::write_all(&entries, &empty_installed(), false).unwrap();

        let path = target_dir.join("my-dev.yaml");
        assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);

        let saved: KubeConfig = ioutil::read_yaml(&path).unwrap();
        assert_eq!(saved.contexts[0].name, "my-dev");
        assert_eq!(saved.current_context.as_deref(), Some("my-dev"));
        assert_eq!(
            saved.clusters[0]
                .cluster
                .get("certificate-authority")
                .and_then(Value::as_str),
            Some(src_dir.join("certs/ca.crt").to_str().unwrap())
        );

        // Multi-context with custom name rejected; without rename splits into 2 files.
        assert!(ImportEntry::split_from(&sample_multi(), None, &target_dir, Some("x")).is_err());
        let multi_dir = tmp.path().join("multi");
        let entries = ImportEntry::split_from(&sample_multi(), None, &multi_dir, None).unwrap();
        ImportEntry::write_all(&entries, &empty_installed(), false).unwrap();
        assert!(multi_dir.join("dev.yaml").exists());
        assert!(multi_dir.join("prod.yaml").exists());
    }

    #[test]
    fn test_conflict_and_force() {
        let tmp = TempDir::new().unwrap();
        let target_dir = tmp.path().join("kubie");
        let other_dir = tmp.path().join("other");

        let mut existing = sample_multi();
        existing.contexts.retain(|c| c.name == "prod");
        let other_path = other_dir.join("old.yaml");
        existing.write_to_file(&other_path).unwrap();
        let before = fs::read_to_string(&other_path).unwrap();

        let settings = Settings {
            configs: Configs {
                include: vec![format!("{}/*.yaml", other_dir.display())],
                exclude: vec![],
            },
            ..Settings::default()
        };
        let installed = kubeconfig::load(settings.get_kube_configs_paths().unwrap()).unwrap();
        let entries = ImportEntry::split_from(&sample_multi(), None, &target_dir, None).unwrap();

        // Without --force: fails atomically before writing any file.
        assert!(ImportEntry::write_all(&entries, &installed, false).is_err());
        assert!(!target_dir.join("dev.yaml").exists());

        // With --force: writes target files and leaves other files untouched.
        ImportEntry::write_all(&entries, &installed, true).unwrap();
        assert!(target_dir.join("dev.yaml").exists());
        assert!(target_dir.join("prod.yaml").exists());
        assert_eq!(fs::read_to_string(&other_path).unwrap(), before);
    }
}
