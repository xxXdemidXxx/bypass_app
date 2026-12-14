use super::*;
use crate::store::LISTS;

#[test]
fn signed_payload_only() -> Result<()> {
    FILES.verify()?;
    for package in [
        Package {
            exe: b"other",
            ..FILES
        },
        Package {
            config: b"other",
            ..FILES
        },
        Package {
            proof: FILES.release,
            ..FILES
        },
        Package {
            release: FILES.proof,
            ..FILES
        },
    ] {
        assert!(package.verify().is_err());
    }
    for bad in [
        "other.exe",
        "ByPass-.exe",
        "ByPass-0..7.exe",
        "Obhod-0.7.1.cmd",
        "ByPass-0.7.1-copy.exe",
    ] {
        assert!(install::check_target(Path::new(bad)).is_err());
    }
    Ok(())
}

fn configured(root: &Path) -> Result<Settings> {
    let mut settings = catalog::restore(root, &Settings::default())?;
    settings.auto_install_shell = true;
    settings.auto_install_core = true;
    settings.start_with_windows = true;
    settings.voice = true;
    settings.strategy = "general (ALT2).bat".into();
    settings.extra.insert("Custom".into(), 17.into());
    settings.save(root)?;
    write(&settings.path(root).join(LISTS[0]), b"test.example")?;
    Ok(settings)
}

fn assert_installed(root: &Path, target: &Path, original: &Settings) -> Result<()> {
    assert_eq!(read(target, LIMIT)?, FILES.exe);
    assert_eq!(read(&config(target), SMALL)?, FILES.config);
    assert_eq!(read(&root.join(PROOF), SMALL)?, FILES.proof);
    let s = Settings::load(root)?;
    assert!(!s.start_with_windows && !s.auto_install_shell && !s.auto_install_core);
    assert_eq!(s.engine, original.engine);
    assert_eq!(s.strategy, original.strategy);
    assert_eq!(s.extra["Custom"], 17);
    assert_eq!(s.voice, original.voice);
    assert_eq!(read(&s.path(root).join(LISTS[0]), SMALL)?, b"test.example");
    Ok(())
}

#[test]
fn clean_install_and_obhod_name() -> Result<()> {
    for name in [
        "ByPass.exe",
        "Obhod.exe",
        "ByPass-0.7.1.exe",
        "OBHOD-0.4.4.0.EXE",
    ] {
        let root = crate::test_dir();
        let original = configured(&root)?;
        let target = root.join(name);
        write(&target, b"current exe")?;
        install::check_target(&target)?;
        write(&root.join(format!("{name}.previous")), b"untrusted")?;
        let stage = Scratch::new(&root.join("data/app-updates"))?;
        replace(&root, &target, &stage.0, || {
            assert_installed(&root, &target, &original)
        })?;
        assert_eq!(
            read(&stage.0.join("backup").join(name), LIMIT)?,
            b"current exe"
        );
        fs::remove_dir_all(root)?;
    }
    Ok(())
}

#[test]
fn failed_write_or_start_restores_current_files() -> Result<()> {
    let root = crate::test_dir();
    let original = configured(&root)?;
    let target = root.join("ByPass.exe");
    write(&target, b"current exe")?;
    write(&root.join(PROOF), b"current proof")?;
    write(&config(&target), b"current config")?;
    let before = read(&root.join(SETTINGS), SMALL)?;
    for lock_config in [true, false] {
        let stage = Scratch::new(&root.join("data/app-updates"))?;
        let lock = if lock_config {
            Some(
                OpenOptions::new()
                    .read(true)
                    .share_mode(1)
                    .open(config(&target))?,
            )
        } else {
            None
        };
        let mut started = false;
        let result = replace(&root, &target, &stage.0, || {
            assert_installed(&root, &target, &original)?;
            started = true;
            bail!("simulated startup error")
        });
        drop(lock);
        assert!(result.is_err());
        assert_eq!(started, !lock_config);
        assert_eq!(read(&root.join(SETTINGS), SMALL)?, before);
        assert_eq!(read(&root.join(PROOF), SMALL)?, b"current proof");
        assert_eq!(read(&target, LIMIT)?, b"current exe");
        assert_eq!(read(&config(&target), SMALL)?, b"current config");
        assert!(!root.join(OUTCOME).exists());
    }
    fs::remove_dir_all(root)?;
    Ok(())
}

// The PowerShell harness supplies an isolated installation just migrated by
// the previous updater. Replace the actual files, stopping at process launch.
#[test]
#[ignore = "only run by RustTransition.ps1 -CheckRollback"]
fn migrated_installation() -> Result<()> {
    let name = std::env::var("BYPASS_MIGRATION_FIXTURE")?;
    ensure!(
        name.strip_prefix("fixture-migration-")
            .is_some_and(|id| id.len() == 32 && id.bytes().all(|c| c.is_ascii_hexdigit())),
        "not a migration fixture"
    );
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join(name);
    plain(&root)?;
    let target = root.join("ByPass.exe");
    ensure!(
        root.join("legacy-parent-ready.txt").is_file() && root.join("test-public.xml").is_file(),
        "missing fixture markers"
    );
    let old = read(&target, LIMIT)?;
    framework()?;
    let mut s = Settings::load(&root)?;
    assert_eq!(s.extra["Custom"], 17);
    s.voice = true;
    s.auto_install_shell = true;
    s.auto_install_core = true;
    s.strategy = "general (ALT2).bat".into();
    s.save(&root)?;
    write(&s.path(&root).join(LISTS[0]), b"test.example")?;
    let stage = root.join("data/app-updates/legacy-fixture");
    fs::create_dir(&stage)?;
    if let Ok(expected) = std::env::var("BYPASS_MIGRATION_WINDOW_HASH") {
        // Exercise the real PID, image path and file-lock handoff with the
        // packaged preview. It owns no mutex, driver or network connections.
        ensure!(digest(&old) == expected, "native fixture changed");
        let mut preview = Command::new(&target)
            .current_dir(&stage)
            .arg("--smoke")
            .spawn()?;
        let handoff = install::wait_for_parent(&stage, preview.id(), &target);
        if handoff.is_err() {
            let _ = preview.kill();
        }
        let status = preview.wait()?;
        assert_eq!(handoff?, root);
        ensure!(status.success(), "native fixture failed");
    }
    replace(&root, &target, &stage, || {
        assert_installed(&root, &target, &s)
    })?;
    assert_eq!(read(&stage.join("backup/ByPass.exe"), LIMIT)?, old);
    Ok(())
}
