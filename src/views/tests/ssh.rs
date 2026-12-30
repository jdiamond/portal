use super::harness::*;
use serde_json::{Value, json};
use std::process::{Command, Output};

/// The `ssh` view, with an `ssh` first on `PATH` that reads a config of the
/// test's own and never connects. The real one finds `~/.ssh` without `HOME`,
/// so it must not run without `-F`.
struct Ssh(Home);

impl Ssh {
    fn new(config: &str) -> Self {
        let ssh = Self(Home::new());
        ssh.write("config", config);
        ssh.stand_in(
            r#"case $1 in
  -G | -v) exec /usr/bin/ssh -F "$HOME/config" "$@" ;;
esac
echo "connecting: $*"
exit "${STATUS:-0}""#,
        );
        ssh
    }

    fn write(&self, name: &str, contents: &str) {
        std::fs::write(self.0.path(name), contents).unwrap();
    }

    fn stand_in(&self, script: &str) {
        use std::os::unix::fs::PermissionsExt;
        self.write("code/ssh", &format!("#!/bin/sh\n{script}\n"));
        let executable = std::fs::Permissions::from_mode(0o755);
        std::fs::set_permissions(self.0.path("code/ssh"), executable).unwrap();
    }

    fn command(&self, script: &str) -> Command {
        let mut command = self.0.command(script);
        let path = std::env::var("PATH").unwrap();
        let bin = self.0.path("code");
        command.env("PATH", format!("{}:{path}", bin.display()));
        command
    }

    fn list(&self) -> Output {
        let view = loaded("default_view = \"ssh\"");
        self.command(&view.list.command).output().unwrap()
    }

    fn names(&self) -> Vec<String> {
        let output = self.list();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout)
            .unwrap()
            .lines()
            .map(str::to_string)
            .collect()
    }

    fn details(&self, name: &str) -> Value {
        let view = loaded("default_view = \"ssh\"");
        let command = fill_item(&view.details.unwrap().command, &json!({ "id": name }));
        let output = self.command(&command).output().unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        serde_json::from_slice(&output.stdout).unwrap()
    }

    /// Connect to `name`, where ssh ends with `status`.
    fn connect(&self, name: &str, status: i32) -> Output {
        let view = loaded("default_view = \"ssh\"");
        let command = script(&view.actions["connect"]);
        self.command(&fill_item(command, &json!({ "id": name })))
            .env("STATUS", status.to_string())
            .stdin(std::process::Stdio::null())
            .output()
            .unwrap()
    }
}

#[test]
fn the_ssh_view_lists_the_names_on_host_lines() {
    let ssh = Ssh::new(
        "# Host commented\n\
         Host one two\t three # four\n\
         HOST=five\n  \
         host = six\n\
         Host \"seven\" 'eight' a#b\n\
         Host *.example.com web? !not nine\n\
         Host one five\n\
         \tHostName host.example.com\n\
         Host *\n  User someone\n\
         Host ten\r\n",
    );

    assert_eq!(
        ssh.names(),
        [
            "one", "two", "three", "five", "six", "seven", "eight", "a#b", "nine", "ten"
        ]
    );
}

#[test]
fn the_ssh_view_lists_included_hosts_after_the_file_including_them() {
    let ssh = Ssh::new("");
    let home = ssh.0.path("with space");
    std::fs::create_dir_all(home.join("more/a dir's.conf")).unwrap();
    let home = home.display();
    ssh.write(
        "config",
        &format!(
            "Host first\nInclude \"{home}/more/*.conf\" \"{home}/absent\"\nHost middle\n\
             Match host nothing\n  Include \"{home}/in match\"\nHost last\n"
        ),
    );
    ssh.write(
        "with space/more/a.conf",
        &format!("Host a\n  Include \"{home}/nested\"\nHost after-nested\n"),
    );
    ssh.write("with space/more/b.conf", "Host b\n");
    ssh.write("with space/nested", "Host nested\n");
    ssh.write("with space/in match", "Host matched\n");

    // The order ssh reads the files in.
    assert_eq!(
        ssh.names(),
        [
            "first",
            "middle",
            "last",
            "a",
            "after-nested",
            "nested",
            "b",
            "matched"
        ]
    );
}

#[test]
fn the_ssh_view_is_empty_without_hosts() {
    let ssh = Ssh::new("Host *\n  User someone\n");

    assert!(ssh.names().is_empty());
}

#[test]
fn the_ssh_view_fails_with_what_ssh_says_of_a_config_it_refuses() {
    let ssh = Ssh::new("Host a\nNonsense yes\n");

    let output = ssh.list();

    assert!(!output.status.success());
    assert!(output.stdout.is_empty());
    let said = String::from_utf8_lossy(&output.stderr);
    assert!(
        said.contains("Bad configuration option: nonsense"),
        "{said}"
    );
    assert!(!said.contains("debug") && !said.contains('\r'), "{said}");
}

#[test]
fn ssh_details_are_what_ssh_would_use() {
    let ssh = Ssh::new(
        "Host web\n  HostName web.example.com\n  User deploy\n  Port 2222\nHost *\n  User me\n",
    );

    assert_eq!(
        ssh.details("web"),
        json!({ "hostname": "web.example.com", "user": "deploy", "port": "2222" })
    );
    assert_eq!(
        ssh.details("plain"),
        json!({ "hostname": "plain", "user": "me", "port": "22" })
    );
}

#[test]
fn connecting_asks_before_going_back_only_when_ssh_itself_failed() {
    let ssh = Ssh::new("");

    // The status of the last remote command is no failure to connect.
    for status in [0, 1, 130] {
        let output = ssh.connect("web", status);
        assert!(output.status.success(), "{status}");
        assert_eq!(output.stdout, b"connecting: -- web\n");
        assert!(output.stderr.is_empty(), "{status}");
    }

    let output = ssh.connect("web", 255);
    assert_eq!(output.status.code(), Some(255));
    assert!(String::from_utf8_lossy(&output.stderr).contains("Press Enter"));
}

#[test]
fn an_ssh_host_name_is_never_read_as_an_option_or_by_the_shell() {
    let ssh = Ssh::new("Host -V $(false);`false`&\n");
    let view = loaded("default_view = \"ssh\"");

    for name in ssh.names() {
        let connected = ssh.connect(&name, 0);
        let said = String::from_utf8_lossy(&connected.stdout);
        assert_eq!(said, format!("connecting: -- {name}\n"));

        let command = fill_item(
            &view.details.as_ref().unwrap().command,
            &json!({ "id": name }),
        );
        let output = ssh.command(&command).output().unwrap();
        let said = String::from_utf8_lossy(&output.stderr);
        // ssh refuses such a name, rather than taking `-V` to print its version.
        assert!(!said.contains("OpenSSH_"), "{said}");
    }
}
