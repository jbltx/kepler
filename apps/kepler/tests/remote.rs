//! Agents on other machines: the real commands, over TLS and without the project.

mod support;

use std::{fs, path::Path, process::Command};

use serde_json::{Value, json};
use support::{Hub, Project, mcp::Client};

const BURN: &str = "effects/burn.json";

/// A hub with a certificate for `localhost`, and what ada needs on her machine.
struct There {
    project: Project,
    /// Her machine. It has no project.
    home: Project,
    hub: Hub,
}

impl There {
    fn new() -> Self {
        let project = Project::new(&[(BURN, json!({ "period": 1.0 }))]);
        let home = Project::new(&[]);
        fs::remove_dir_all(home.root.join(".kepler")).unwrap();

        // One authority signs the certificate of the hub, as on the web.
        let mut authority = rcgen::CertificateParams::new([]).unwrap();
        authority.is_ca = rcgen::IsCa::Ca(rcgen::BasicConstraints::Unconstrained);
        let key = rcgen::KeyPair::generate().unwrap();
        let root = authority.self_signed(&key).unwrap();
        write(&home.root.join("root.pem"), &root.pem());
        let issuer = rcgen::Issuer::new(authority, key);
        let key = rcgen::KeyPair::generate().unwrap();
        let hub = rcgen::CertificateParams::new(["localhost".to_owned()]).unwrap();
        let hub = hub.signed_by(&key, &issuer).unwrap();
        write(&project.root.join("cert.pem"), &hub.pem());
        write(&project.root.join("key.pem"), &key.serialize_pem());

        let token = project.command(&["token", "add", "ada"]).output().unwrap();
        let token = String::from_utf8(token.stdout).unwrap();
        write(&home.root.join("ada.token"), &token);
        let listen = ["--listen", "127.0.0.1:0"];
        let tls = ["--cert", "cert.pem", "--key", "key.pem"];
        let hub = project.serve_with(&[listen.as_slice(), &tls].concat());
        Self { project, home, hub }
    }

    /// A command on her machine.
    fn command(&self, first: &str) -> Command {
        let address = self.hub.said["others"]["address"].as_str().unwrap();
        let port = address.rsplit_once(':').unwrap().1;
        let mut command = self.home.command(&[]);
        let program = command.get_program().to_owned();
        command = Command::new(program);
        command
            .arg(first)
            .current_dir(&self.home.root)
            .env("KEPLER_AGENT", "ada")
            .env("KEPLER_HUB", format!("localhost:{port}"))
            .env("KEPLER_TOKEN_FILE", self.home.root.join("ada.token"))
            .env("SSL_CERT_FILE", self.home.root.join("root.pem"))
            .env("XDG_STATE_HOME", self.home.root.join("state"))
            .env_remove("KEPLER_TOKEN")
            .env_remove("KEPLER_HUB_FINGERPRINT");
        command
    }
}

/// Only the user can read it.
fn write(file: &Path, text: &str) {
    fs::write(file, text).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(file, fs::Permissions::from_mode(0o600)).unwrap();
    }
}

/// The exit code, and all that it printed.
fn run(command: &mut Command) -> (i32, String) {
    let output = command.output().unwrap();
    let text = [output.stdout, output.stderr].concat();
    let text = String::from_utf8(text).unwrap();
    (output.status.code().unwrap(), text)
}

#[test]
fn an_agent_works_from_a_machine_without_the_project() {
    let there = There::new();
    let hub = |args: &[&str]| run(there.command("hub").args(args));
    let (code, text) = hub(&["open", "--role", "author", "tune fire"]);
    assert_eq!(code, 0, "{text}");
    let (code, text) = hub(&["read", BURN]);
    assert!(code == 0 && text.contains("1.0"), "{text}");
    // Her session and nothing else is in the folder for state. The project got no seat.
    assert!(!there.home.root.join(".kepler").exists());
    assert!(there.home.root.join("state/kepler/hubs").exists());
    assert!(!there.project.root.join(".kepler/local/agents").exists());

    // The same with the tools of `kepler mcp`, which also ends that session.
    let mut ada = Client::run(there.command("mcp"));
    ada.ok("start", json!({ "goal": "tune fire" }));
    let read = ada.ok("read", json!({ "paths": [BURN] }));
    let base = support::mcp::revision(&read);
    ada.ok("workspace", json!({ "do": "fork" }));
    let change = json!({ "do": "set", "path": format!("{BURN}#/period"), "value": 0.5 });
    let edit = json!({ "base": base, "reads": [], "why": "slow", "changes": [change] });
    ada.ok("edit", edit);
    ada.ok("workspace", json!({ "do": "submit", "why": "slow" }));
    assert_eq!(there.project.json(BURN)["period"], 0.5);
}

#[test]
fn who_can_not_join_hears_why_and_no_secret() {
    let there = There::new();
    let token = fs::read_to_string(there.home.root.join("ada.token")).unwrap();
    let open = ["open", "--role", "author", "tune fire"];
    let try_with = |change: &dyn Fn(&mut Command)| {
        let mut command = there.command("hub");
        command.args(open);
        change(&mut command);
        let (code, text) = run(&mut command);
        assert!(!text.contains(token.trim_end()), "{text}");
        (code, text)
    };
    let (code, text) = try_with(&|c| {
        c.env_remove("KEPLER_TOKEN_FILE");
    });
    assert!(code == 2 && text.contains("needs a token"), "{text}");
    let (code, text) = try_with(&|c| {
        c.env_remove("SSL_CERT_FILE");
    });
    assert!(code == 3 && text.contains("certificate"), "{text}");
    // The certificate is for the name, not for the address.
    let port = there.hub.said["others"]["address"].clone();
    let (code, text) = try_with(&|c| {
        c.env("KEPLER_HUB", port.as_str().unwrap());
    });
    assert!(code == 3 && text.contains("certificate"), "{text}");
    // A token without a hub must not turn her into the user of this machine.
    let (code, text) = try_with(&|c| {
        c.env_remove("KEPLER_HUB");
    });
    assert!(code == 2 && text.contains("no hub"), "{text}");
    let (code, text) = try_with(&|c| {
        c.args(["--as", "bob"]);
    });
    assert!(code == 1 && text.contains("belongs to ada"), "{text}");

    let removed = there.project.command(&["token", "remove", "ada"]);
    assert_eq!(run(&mut { removed }).0, 0);
    let (code, text) = try_with(&|_| {});
    assert!(
        code == 3 && text.contains("doesn't know your token"),
        "{text}"
    );
    // It doesn't try until the time is up.
    let mut ada = Client::run(there.command("mcp"));
    let answer: Value = ada.ask(
        "tools/call",
        json!({ "name": "start", "arguments": { "goal": "tune fire" } }),
    );
    let text = answer.to_string();
    assert!(text.contains("Trying again won't help"), "{text}");
}

#[test]
fn a_hub_listens_for_others_only_with_all_it_needs() {
    let project = Project::new(&[]);
    let serve = |options: &[&str]| run(&mut project.command(&[&["serve"], options].concat()));
    let listen = ["--listen", "127.0.0.1:0"];
    assert_eq!(serve(&listen).0, 2);
    assert_eq!(serve(&["--cert", "cert.pem", "--key", "key.pem"]).0, 2);
    let all = [&listen[..], &["--cert", "cert.pem", "--key", "key.pem"]].concat();
    let (code, text) = serve(&all);
    assert!(code == 1 && text.contains("no agent has a token"), "{text}");
    // One that runs already doesn't listen for others, so this must not look as if it did.
    let _hub = project.serve();
    let (code, text) = serve(&all);
    assert!(code == 1 && text.contains("runs already"), "{text}");
}
