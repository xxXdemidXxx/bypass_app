#![windows_subsystem = "windows"]
mod catalog;
mod host;
mod install;
mod intro;
mod journal;
mod legacy;
mod network;
mod splash;
mod store;
mod strategy;
mod telegram;
mod ui;
mod updates;
mod windows;
mod worker;
#[cfg(test)]
fn test_dir() -> std::path::PathBuf {
    let path = std::env::current_dir().unwrap().join(format!(
        "tests/fixture-rust-{:032x}",
        rand::random::<u128>()
    ));
    std::fs::create_dir(&path).unwrap();
    path
}
fn run(args: &[String], preview: bool) -> anyhow::Result<()> {
    use anyhow::Context;
    let exe = std::env::current_exe()?;
    let root = exe.parent().context("Нет папки приложения")?;
    match args.first().map(String::as_str) {
        Some("--engine-host") if args.len() == 3 => {
            return host::serve(root, args[1].parse()?, args[2].parse()?)
        }
        Some("--apply-native") if args.len() >= 3 => {
            return install::apply(root, args[1].parse()?, args[2].as_ref(), &args[3..])
        }
        Some("--apply-legacy") if args.len() == 3 => {
            return legacy::apply(root, args[1].parse()?, args[2].as_ref())
        }
        Some("--engine-host" | "--apply-native" | "--apply-update" | "--apply-legacy") => {
            anyhow::bail!("Неправильные параметры")
        }
        _ => (),
    }
    let _instance = if preview {
        None
    } else if let Some(lock) = windows::instance() {
        Some(lock)
    } else {
        return Ok(());
    };
    let s = store::Settings::load(root)?;
    if !preview && catalog::BUNDLED && !root.join("data").try_exists()? {
        // First run of a standalone build. Never replace a migrated installation.
        // A read-only folder is handled by the recovery screen in the app.
        let _ = catalog::restore(root, &s);
    }
    ui::launch(root.to_owned(), s, args, preview)
}
fn main() {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let preview = matches!(args.as_slice(),[arg] if matches!(arg.as_str(),"--smoke"|"--smoke-stress"|"--smoke-small"));
    if let Err(e) = run(&args, preview) {
        if preview {
            eprintln!("{e:#}");
        } else {
            windows::error(&format!("{e:#}"));
        }
        std::process::exit(1)
    }
}
