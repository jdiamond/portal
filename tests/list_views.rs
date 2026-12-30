use std::process::Command;

#[test]
fn list_views_omits_hidden_files_and_builtins() {
    let temp = tempfile::tempdir().unwrap();
    let views = temp.path().join("views");
    std::fs::create_dir(&views).unwrap();
    std::fs::write(views.join("visible.toml"), "[list]\ncommand = \"true\"\n").unwrap();
    std::fs::write(
        views.join("hidden.toml"),
        "hidden = true\n[list]\ncommand = \"true\"\n",
    )
    .unwrap();
    let config = temp.path().join("config.toml");
    std::fs::write(&config, "[views.npm-global]\nhidden = true\n").unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_portal"))
        .arg("--config")
        .arg(&config)
        .arg("--list-views")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let names: Vec<&str> = std::str::from_utf8(&output.stdout)
        .unwrap()
        .lines()
        .collect();
    assert!(names.contains(&"visible"), "{names:?}");
    assert!(!names.contains(&"hidden"), "{names:?}");
    assert!(!names.contains(&"npm-global"), "{names:?}");
}
