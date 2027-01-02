//! The package that `kepler build` makes for each target: one row of [`FORMATS`] per platform. A
//! new platform adds a row, not a code path: the build reads where the program, the data and the
//! platform's own files go from its row.

/// How the package of a target is made.
#[derive(Debug, PartialEq, Eq)]
pub enum Kind {
    /// A program compiled on this system, with the project's data beside it.
    Native(Native),
    /// The files that the web page reads: no program, the blocks cooked to wasm.
    Web,
    /// Not made yet. It says what the package will be and what building it needs.
    Later(&'static str),
}

/// Where the files of a native package go, in its folder. `{name}` stands for the project's crate
/// name, `{title}` for the project's name, and `{id}` for the crate name as a part of an
/// identifier, such as a bundle's: letters, digits and `-` only.
#[derive(Debug, PartialEq, Eq)]
pub struct Native {
    /// The system it is built on, as `std::env::consts::OS` names it: it is always the system it
    /// runs on, as no cross toolchain is needed.
    pub os: &'static str,
    /// The player, with `/` in between.
    pub program: &'static str,
    /// The server of the project, with `/` in between.
    pub server: &'static str,
    /// The folder of the project's data, with `/` in between.
    pub data: &'static str,
    /// Other files of the platform, such as a bundle's description: each path, and its text.
    pub files: &'static [(&'static str, &'static str)],
}

/// The package of one target.
#[derive(Debug, PartialEq, Eq)]
pub struct Format {
    /// What `--target` calls it.
    pub target: &'static str,
    pub kind: Kind,
}

/// What Finder reads of an app bundle. The values are XML-escaped.
const INFO_PLIST: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>CFBundleDevelopmentRegion</key>
	<string>en</string>
	<key>CFBundleDisplayName</key>
	<string>{title}</string>
	<key>CFBundleExecutable</key>
	<string>{name}</string>
	<key>CFBundleIdentifier</key>
	<string>kepler.game.{id}</string>
	<key>CFBundleInfoDictionaryVersion</key>
	<string>6.0</string>
	<key>CFBundleName</key>
	<string>{title}</string>
	<key>CFBundlePackageType</key>
	<string>APPL</string>
	<key>CFBundleShortVersionString</key>
	<string>0.0.0</string>
	<key>CFBundleVersion</key>
	<string>0</string>
	<key>NSHighResolutionCapable</key>
	<true/>
</dict>
</plist>
"#;

/// The package of each target, in the order of the help.
pub const FORMATS: &[Format] = &[
    Format {
        target: "linux",
        kind: Kind::Native(Native {
            os: "linux",
            program: "{name}",
            server: "{name}-server",
            data: "project",
            files: &[],
        }),
    },
    Format {
        target: "windows",
        kind: Kind::Native(Native {
            os: "windows",
            program: "{name}.exe",
            server: "{name}-server.exe",
            data: "project",
            files: &[],
        }),
    },
    Format {
        target: "macos",
        kind: Kind::Native(Native {
            os: "macos",
            program: "{name}.app/Contents/MacOS/{name}",
            server: "{name}.app/Contents/MacOS/{name}-server",
            data: "{name}.app/Contents/Resources/project",
            files: &[("{name}.app/Contents/Info.plist", INFO_PLIST)],
        }),
    },
    Format {
        target: "web",
        kind: Kind::Web,
    },
    Format {
        target: "ios",
        kind: Kind::Later(
            "an Xcode project or an .ipa, with its Info.plist, icons and the project's data. It \
             needs Xcode, and `kepler build` doesn't make it yet",
        ),
    },
    Format {
        target: "android",
        kind: Kind::Later(
            "an .apk or .aab with its Gradle project, manifest, icons and the project's data. It \
             needs the Android SDK and NDK, and `kepler build` doesn't make it yet",
        ),
    },
];

/// The format of `target`.
///
/// # Errors
/// A target of no row, naming those there are.
pub fn format(target: &str) -> Result<&'static Format, String> {
    FORMATS.iter().find(|f| f.target == target).ok_or_else(|| {
        let names: Vec<&str> = FORMATS.iter().map(|f| f.target).collect();
        format!(
            "--target {target}: no such target; choose one of {}",
            names.join(", ")
        )
    })
}

/// The format of the system this runs on, if `kepler build` can make one here.
pub fn here() -> Option<&'static Format> {
    native_on(std::env::consts::OS)
}

/// The native format built on the system `os`.
fn native_on(os: &str) -> Option<&'static Format> {
    FORMATS
        .iter()
        .find(|f| matches!(&f.kind, Kind::Native(n) if n.os == os))
}

/// `name` as a part of an identifier: each character but an ASCII letter, a digit or `-` becomes
/// `-`, as Apple's bundle identifiers allow only those and `.`, which separates the parts.
fn identifier(name: &str) -> String {
    name.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' {
                c
            } else {
                '-'
            }
        })
        .collect()
}

/// `text` with `{name}`, `{id}` and `{title}` replaced, the title escaped for XML when `xml` is
/// set.
pub fn filled(text: &str, name: &str, title: &str, xml: bool) -> String {
    let title = if xml {
        title
            .replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
            .replace('"', "&quot;")
            .replace('\'', "&apos;")
    } else {
        title.to_owned()
    };
    text.replace("{name}", name)
        .replace("{id}", &identifier(name))
        .replace("{title}", &title)
}

/// The platform's own files of the package `native` of the project `title`, whose crate is
/// `name`: each path in the package, and its text.
pub fn files(native: &Native, name: &str, title: &str) -> Vec<(String, String)> {
    (native.files.iter())
        .map(|(path, text)| {
            let path = filled(path, name, title, false);
            let xml = path.ends_with(".plist") || path.ends_with(".xml");
            let text = filled(text, name, title, xml);
            (path, text)
        })
        .collect()
}

/// The path from the folder of the program `program` to the folder `data`, both relative to the
/// package: what the program looks for beside itself.
pub fn data_from_program(program: &str, data: &str) -> String {
    let from: Vec<&str> = program.split('/').collect();
    let from = &from[..from.len() - 1];
    let to: Vec<&str> = data.split('/').collect();
    let shared = from.iter().zip(&to).take_while(|(a, b)| a == b).count();
    let mut parts = vec![".."; from.len() - shared];
    parts.extend(&to[shared..]);
    parts.join("/")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_target_has_one_row() {
        for (i, a) in FORMATS.iter().enumerate() {
            assert!(
                FORMATS[i + 1..].iter().all(|b| b.target != a.target),
                "{}",
                a.target
            );
        }
        assert_eq!(format("linux").unwrap().target, "linux");
        let said = format("dos").unwrap_err();
        assert!(said.starts_with("--target dos: no such target"), "{said}");
        assert!(
            said.contains("linux, windows, macos, web, ios, android"),
            "{said}"
        );
    }

    /// Each desktop system that the engine builds on has its native row.
    #[test]
    fn each_desktop_builds_its_own_package() {
        for os in ["linux", "windows", "macos"] {
            assert_eq!(native_on(os).unwrap().target, os);
        }
        assert_eq!(native_on("plan9"), None);
        #[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
        assert!(here().is_some());
    }

    #[test]
    fn the_program_finds_its_data() {
        assert_eq!(data_from_program("game", "project"), "project");
        assert_eq!(data_from_program("game.exe", "project"), "project");
        assert_eq!(
            data_from_program("g.app/Contents/MacOS/g", "g.app/Contents/Resources/project"),
            "../Resources/project"
        );
        assert_eq!(data_from_program("bin/g", "project"), "../project");
    }

    /// The bundle's description names the program, and a title can't break its XML.
    #[test]
    fn the_bundle_names_its_program() {
        let Kind::Native(macos) = &format("macos").unwrap().kind else {
            panic!("macos isn't native");
        };
        let files = files(macos, "drift", "Drift & <Co>");
        assert_eq!(files.len(), 1);
        let (path, text) = &files[0];
        assert_eq!(path, "drift.app/Contents/Info.plist");
        assert!(
            text.contains("<key>CFBundleExecutable</key>\n\t<string>drift</string>"),
            "{text}"
        );
        assert!(
            text.contains("<string>Drift &amp; &lt;Co&gt;</string>"),
            "{text}"
        );
        assert_eq!(filled("{name}/{title}", "a", "B&", false), "a/B&");
    }

    /// A crate name may hold `_`, which a bundle identifier can't: the identifier has `-`
    /// there, and the bundle still runs the program by its own name.
    #[test]
    fn a_bundle_identifier_holds_only_what_apple_allows() {
        let Kind::Native(macos) = &format("macos").unwrap().kind else {
            panic!("macos isn't native");
        };
        let (_, text) = &files(macos, "my_game", "My Game")[0];
        assert!(
            text.contains("<key>CFBundleExecutable</key>\n\t<string>my_game</string>"),
            "{text}"
        );
        assert!(
            text.contains("<key>CFBundleIdentifier</key>\n\t<string>kepler.game.my-game</string>"),
            "{text}"
        );
        assert_eq!(identifier("a_b.c-9"), "a-b-c-9");
    }
}
