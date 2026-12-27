use std::{collections::HashMap, process::Command};

use crate::conf::Configuration;
use anyhow::{Context, Result, bail};
use camino_fs::{Utf8Path, Utf8PathBuf, Utf8PathExt};
use uniffi_bindgen::{
    BindgenLoader, BindgenPaths, BindgenPathsLayer, GlobalConfig,
    bindings::{GenerateOptions, TargetLanguage, generate_with_bindgen_paths},
};

/// Finds the files of the crates independently of the current directory
struct CratePaths {
    crate_roots: HashMap<String, Utf8PathBuf>,
    target_name: String,
    udl_file: Utf8PathBuf,
}

impl CratePaths {
    fn layer(conf: &Configuration) -> BindgenPaths {
        let mut paths = BindgenPaths::default();
        paths.add_layer(Self {
            crate_roots: conf.crate_roots.clone(),
            target_name: conf.target_name.clone(),
            udl_file: conf.cargo_section.udl_file.clone(),
        });
        paths
    }
}

impl BindgenPathsLayer for CratePaths {
    fn get_crate_root(&self, crate_name: &str) -> Option<Utf8PathBuf> {
        self.crate_roots.get(crate_name).cloned()
    }

    fn get_udl_path(&self, crate_name: &str, udl_name: &str) -> Option<Utf8PathBuf> {
        if crate_name == self.target_name {
            return Some(self.udl_file.clone());
        }
        let root = self.get_crate_root(crate_name)?;
        Some(root.join("src").join(format!("{udl_name}.udl")))
    }
}

pub fn generate(conf: &Configuration) -> Result<()> {
    build_lib(conf).context("building lib before generating bindings")?;
    println!(
        "Generating Swift bindings for {}",
        conf.cargo_section.package_name
    );
    let options = GenerateOptions {
        languages: vec![TargetLanguage::Swift],
        source: conf.dylib_file(),
        out_dir: conf.bindings_build_dir.clone(),
        crate_filter: Some(conf.target_name.clone()),
        ..Default::default()
    };
    check_single_crate(conf)?;
    generate_with_bindgen_paths(options, CratePaths::layer(conf))?;
    fix_modulemap_file(&conf.bindings_build_dir);
    Ok(())
}

/// The bindings of other crates would be missing from the package
fn check_single_crate(conf: &Configuration) -> Result<()> {
    let loader = BindgenLoader::new(CratePaths::layer(conf), GlobalConfig::default());
    for (crate_name, group) in loader.load_metadata(&conf.dylib_file())? {
        if crate_name != conf.target_name && !group.items.is_empty() {
            bail!("Only one crate can use uniffi, but {crate_name} does too");
        }
    }
    Ok(())
}

fn build_lib(conf: &Configuration) -> Result<()> {
    let manif_arg = format!("--manifest-path={}", conf.manifest_dir.join("Cargo.toml"));

    let mut args = vec!["build", "--color=always", &manif_arg, "--lib"];
    if conf.cli.release {
        args.push("--release");
    }

    let package = conf.cli.package.as_ref().map(|p| format!("--package={p}"));
    if let Some(package) = &package {
        args.push(&package);
    }

    let target_dir = conf
        .cli
        .target_dir
        .as_ref()
        .map(|d| format!("--target-dir={d}"));
    if let Some(target_dir) = &target_dir {
        args.push(&target_dir);
    }

    let out = Command::new("cargo").args(args).output()?;

    if !out.status.success() {
        panic!(
            "Failed to build the library: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
    Ok(())
}

/// the generated module file starts with "module " but it should be "framework module "
fn fix_modulemap_file(out_dir: &Utf8Path) {
    let modulemap_file = out_dir
        .ls()
        .files()
        .filter(|f| f.extension() == Some("modulemap"))
        .next()
        .unwrap();

    let modulemap = modulemap_file.read_string().unwrap();

    if !modulemap.starts_with("module ") {
        panic!("modulemap file does not start with 'module '")
    }

    let mut new_modulemap = String::with_capacity(modulemap.len() + 10);
    new_modulemap.push_str("framework ");
    new_modulemap.push_str(&modulemap);

    modulemap_file.write(new_modulemap.as_bytes()).unwrap();
}
