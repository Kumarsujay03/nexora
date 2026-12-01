// Self-update from GitHub releases.
//
//   nexora update          install the latest release if it is newer
//   nexora update --check  only say whether there is one
//   nexora update --auto   what the daily timer runs (honours auto_update in the config)
//
// A release is installed only if BOTH checks pass:
//   1. its SHA-256 matches the published .sha256
//   2. its SSH signature (.sig) verifies against the release key compiled in below,
//      so a tampered download, a hijacked mirror or a forged release is refused.
// Downloads use curl (or wget); checks use sha256sum and ssh-keygen.

use crate::config::Config;
use crate::notify;
use crate::state;
use crate::sys;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub const REPO: &str = "Kumarsujay03/nexora";
const SIGNER: &str = "nexora-release";
const NAMESPACE: &str = "nexora-release";
pub const PUBLIC_KEY: &str =
    "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIEa8+idACwUvfMyXqzV63WXbfh01J8a13agHcTi/Cyyo";

fn have(tool: &str) -> bool {
    Command::new("sh")
        .args(["-c", &format!("command -v {tool}")])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

fn fetch(url: &str, out: &Path) -> Result<(), String> {
    let ok = if have("curl") {
        Command::new("curl")
            .args(["-fsSL", "--retry", "2", "--max-time", "120", "-o"])
            .arg(out)
            .arg(url)
            .status()
    } else if have("wget") {
        Command::new("wget")
            .args(["-q", "-T", "120", "-O"])
            .arg(out)
            .arg(url)
            .status()
    } else {
        return Err("needs curl or wget".into());
    };
    match ok {
        Ok(s) if s.success() => Ok(()),
        _ => Err(format!("download failed: {url}")),
    }
}

fn fetch_text(url: &str, tmp: &Path) -> Result<String, String> {
    let f = tmp.join("fetch.txt");
    fetch(url, &f)?;
    fs::read_to_string(&f).map_err(|e| e.to_string())
}

/// "1.2.10" > "1.2.9"
pub fn newer(candidate: &str, current: &str) -> bool {
    let parse = |v: &str| -> Vec<u64> {
        v.trim()
            .trim_start_matches('v')
            .split(['.', '-'])
            .map(|p| p.parse().unwrap_or(0))
            .collect()
    };
    let (a, b) = (parse(candidate), parse(current));
    for i in 0..a.len().max(b.len()) {
        let (x, y) = (
            a.get(i).copied().unwrap_or(0),
            b.get(i).copied().unwrap_or(0),
        );
        if x != y {
            return x > y;
        }
    }
    false
}

/// tag_name from the GitHub API reply, without pulling in a JSON parser.
fn tag_from_json(json: &str) -> Option<String> {
    let rest = &json[json.find("\"tag_name\"")? + 10..];
    let rest = &rest[rest.find('"')? + 1..];
    Some(rest[..rest.find('"')?].trim_start_matches('v').to_string())
}

/// NEXORA_UPDATE_BASE (tests): a folder/URL with LATEST and v<ver>/<files>.
fn source(tmp: &Path) -> Result<(String, String), String> {
    if let Ok(base) = std::env::var("NEXORA_UPDATE_BASE") {
        let v = fetch_text(&format!("{base}/LATEST"), tmp)?
            .trim()
            .to_string();
        return Ok((v.clone(), format!("{base}/v{v}")));
    }
    let json = fetch_text(
        &format!("https://api.github.com/repos/{REPO}/releases/latest"),
        tmp,
    )?;
    let v = tag_from_json(&json).ok_or("no release found on GitHub")?;
    Ok((
        v.clone(),
        format!("https://github.com/{REPO}/releases/download/v{v}"),
    ))
}

pub fn arch() -> Option<&'static str> {
    match std::env::consts::ARCH {
        "x86_64" => Some("x86_64"),
        "aarch64" => Some("aarch64"),
        _ => None,
    }
}

fn verify(dir: &Path, name: &str) -> Result<(), String> {
    // 1. checksum
    let want = fs::read_to_string(dir.join(format!("{name}.sha256"))).map_err(|e| e.to_string())?;
    let want = want.split_whitespace().next().unwrap_or("").to_string();
    let out = Command::new("sha256sum")
        .arg(dir.join(name))
        .output()
        .map_err(|_| "needs sha256sum (coreutils)")?;
    let got = String::from_utf8_lossy(&out.stdout)
        .split_whitespace()
        .next()
        .unwrap_or("")
        .to_string();
    if want.len() != 64 || got != want {
        return Err("checksum mismatch: refusing this download".into());
    }
    // 2. signature
    if !have("ssh-keygen") {
        return Err("needs ssh-keygen (openssh-client) to check the release signature".into());
    }
    let allowed = dir.join("allowed_signers");
    fs::write(&allowed, format!("{SIGNER} {PUBLIC_KEY}\n")).map_err(|e| e.to_string())?;
    let file = fs::File::open(dir.join(name)).map_err(|e| e.to_string())?;
    let ok = Command::new("ssh-keygen")
        .args(["-Y", "verify", "-f"])
        .arg(&allowed)
        .args(["-I", SIGNER, "-n", NAMESPACE, "-s"])
        .arg(dir.join(format!("{name}.sig")))
        .stdin(file)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    if !ok {
        return Err("signature check failed: refusing this download".into());
    }
    Ok(())
}

fn cache_dir() -> PathBuf {
    std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| sys::home().join(".cache"))
        .join("nexora")
}

pub fn run(args: &[String]) -> i32 {
    let check = args.iter().any(|a| a == "--check");
    let auto = args.iter().any(|a| a == "--auto");
    let say = |s: &str| {
        if !auto {
            println!("{s}")
        } else {
            eprintln!("{s}")
        }
    };
    if auto {
        let (cfg, _) = Config::load();
        if !cfg.auto_update {
            eprintln!("auto_update = false: skipping");
            return 0;
        }
    }
    let current = env!("CARGO_PKG_VERSION");
    let Some(arch) = arch() else {
        say(&format!(
            "no prebuilt release for {}; update from source (git pull && ./install.sh)",
            std::env::consts::ARCH
        ));
        return 1;
    };
    let tmp = cache_dir().join("update");
    let _ = fs::remove_dir_all(&tmp);
    if let Err(e) = fs::create_dir_all(&tmp) {
        say(&format!("cannot create {}: {e}", tmp.display()));
        return 1;
    }
    let result = (|| -> Result<Option<String>, String> {
        let (latest, base) = source(&tmp)?;
        if !newer(&latest, current) {
            say(&format!("nexora {current} is up to date"));
            return Ok(None);
        }
        if check {
            say(&format!(
                "nexora {latest} is available (you have {current}); run `nexora update`"
            ));
            return Ok(None);
        }
        say(&format!("updating nexora {current} -> {latest}"));
        let name = format!("nexora-{latest}-{arch}.tar.gz");
        for f in [
            name.clone(),
            format!("{name}.sha256"),
            format!("{name}.sig"),
        ] {
            fetch(&format!("{base}/{f}"), &tmp.join(&f))?;
        }
        verify(&tmp, &name)?;
        say("checksum and signature OK");
        let ok = Command::new("tar")
            .arg("-xzf")
            .arg(tmp.join(&name))
            .arg("-C")
            .arg(&tmp)
            .status();
        if !matches!(ok, Ok(s) if s.success()) {
            return Err("could not unpack the release".into());
        }
        let dir = tmp.join(format!("nexora-{latest}"));
        let st = Command::new("bash")
            .arg(dir.join("install.sh"))
            .arg("--update")
            .current_dir(&dir)
            .status();
        if !matches!(st, Ok(s) if s.success()) {
            return Err(
                "the new version's installer failed; the old version is still installed".into(),
            );
        }
        Ok(Some(latest))
    })();
    let _ = fs::remove_dir_all(&tmp);
    match result {
        Ok(Some(v)) => {
            state::push_event(&format!("updated to {v}"));
            if auto {
                notify::send(
                    &format!("Nexora updated to {v}"),
                    "Release notes: github.com/Kumarsujay03/nexora/releases",
                    false,
                    &[],
                );
            }
            say(&format!("nexora {v} installed"));
            0
        }
        Ok(None) => 0,
        Err(e) => {
            say(&format!("update failed: {e}"));
            if auto {
                // short and readable in the HUD; the full reason is in the journal
                let why = if e.starts_with("download failed") || e.contains("no release") {
                    "couldn't reach GitHub, will retry tomorrow".to_string()
                } else {
                    e.clone()
                };
                state::push_event(&format!("update check failed: {why}"));
            }
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn versions() {
        assert!(newer("1.0.1", "1.0.0"));
        assert!(newer("1.2.10", "1.2.9"));
        assert!(newer("v2.0.0", "1.9.9"));
        assert!(!newer("1.0.0", "1.0.0"));
        assert!(!newer("0.9.0", "1.0.0"));
    }
    #[test]
    fn github_json() {
        let j = r#"{"url":"x","tag_name":"v1.4.2","name":"nexora 1.4.2"}"#;
        assert_eq!(tag_from_json(j).as_deref(), Some("1.4.2"));
    }
}
