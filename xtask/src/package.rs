//! Packaging: release build, standard bundle layout, notices, checksums and
//! a user-level install. Nothing here needs elevated rights.

use crate::{root, Args, Res};
use sha2::{Digest, Sha256};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;

struct Platform {
    /// Name used in the package directory.
    os: &'static str,
    /// VST3 architecture folder.
    vst3_arch: &'static str,
    /// File name Cargo gives a `cdylib` called `name`.
    lib: fn(&str) -> String,
    /// File name of the binary inside the VST3 bundle.
    vst3_binary: &'static str,
}

fn platform(target: Option<&str>) -> Res<Platform> {
    let windows = match target {
        Some(t) => t.contains("windows"),
        None => cfg!(windows),
    };
    let linux = match target {
        Some(t) => t.contains("linux"),
        None => cfg!(target_os = "linux"),
    };
    if windows {
        Ok(Platform { os: "windows", vst3_arch: "x86_64-win", lib: |n| format!("{n}.dll"), vst3_binary: "Event Horizon.vst3" })
    } else if linux {
        Ok(Platform { os: "linux", vst3_arch: "x86_64-linux", lib: |n| format!("lib{n}.so"), vst3_binary: "Event Horizon.so" })
    } else {
        Err("only Windows x64 and Linux x86_64 packages are defined".into())
    }
}

fn sha256(path: &Path) -> Res<String> {
    let bytes = std::fs::read(path)?;
    Ok(Sha256::digest(&bytes).iter().map(|b| format!("{b:02x}")).collect())
}

fn files_under(dir: &Path, out: &mut Vec<PathBuf>) -> Res<()> {
    let mut entries: Vec<_> = std::fs::read_dir(dir)?.collect::<Result<_, _>>()?;
    entries.sort_by_key(|e| e.path());
    for e in entries {
        let p = e.path();
        if p.is_dir() {
            files_under(&p, out)?;
        } else {
            out.push(p);
        }
    }
    Ok(())
}

const INSTALL: &str = r#"Event Horizon - installation (no administrator rights needed)

Linux (Ubuntu), per user:
  CLAP:  copy "Event Horizon.clap"         to  ~/.clap/
  VST3:  copy the folder "Event Horizon.vst3"  to  ~/.vst3/

Windows x64, per user:
  CLAP:  copy "Event Horizon.clap"         to  %LOCALAPPDATA%\Programs\Common\CLAP\
  VST3:  copy the folder "Event Horizon.vst3"  to  %LOCALAPPDATA%\Programs\Common\VST3\

Then rescan plugins in your host. In rawDAWg: Settings > Plugins > Scan plugin folders.

System-wide folders (/usr/lib/clap, /usr/lib/vst3, %COMMONPROGRAMFILES%\CLAP,
%COMMONPROGRAMFILES%\VST3) also work but need administrator rights; this
package never writes there by itself.

To remove the plugin, delete the files you copied. User presets live in
~/.local/share/event-horizon/presets (Linux) or %APPDATA%\Event Horizon\Presets (Windows).

Verify the download with SHA256SUMS (sha256sum -c SHA256SUMS on Linux,
Get-FileHash on Windows). Licence: see LICENSE and THIRD-PARTY-NOTICES.md.
"#;

pub fn package(args: &Args) -> Res<()> {
    let target = args.get("--target");
    let plat = platform(target)?;
    let root = root();
    if !args.flag("--no-build") {
        let mut cmd = Command::new(std::env::var("CARGO").unwrap_or_else(|_| "cargo".into()));
        cmd.current_dir(&root).args(["build", "--release", "--locked", "-p", "event-horizon-clap", "-p", "event-horizon-vst3"]);
        if let Some(t) = target {
            cmd.args(["--target", t]);
        }
        if !cmd.status()?.success() {
            return Err("release build failed".into());
        }
    }
    let mut built = root.join("target");
    if let Some(t) = target {
        built = built.join(t);
    }
    let built = built.join("release");
    let version = env!("CARGO_PKG_VERSION");
    let name = format!("event-horizon-{version}-{}-x86_64", plat.os);
    let out = PathBuf::from(args.get("--out").unwrap_or("dist")).join(&name);
    if out.exists() {
        std::fs::remove_dir_all(&out)?;
    }
    let vst3_dir = out.join("Event Horizon.vst3").join("Contents").join(plat.vst3_arch);
    std::fs::create_dir_all(&vst3_dir)?;
    let clap_src = built.join((plat.lib)("event_horizon_clap"));
    let vst3_src = built.join((plat.lib)("event_horizon_vst3"));
    for p in [&clap_src, &vst3_src] {
        if !p.is_file() {
            return Err(format!("missing build output {}", p.display()).into());
        }
    }
    std::fs::copy(&clap_src, out.join("Event Horizon.clap"))?;
    std::fs::copy(&vst3_src, vst3_dir.join(plat.vst3_binary))?;
    std::fs::copy(root.join("LICENSE"), out.join("LICENSE"))?;
    let notices = root.join("THIRD-PARTY-NOTICES.md");
    if !notices.is_file() {
        return Err(
            "THIRD-PARTY-NOTICES.md is missing (generate it with `cargo about generate about.hbs -o THIRD-PARTY-NOTICES.md`)".into()
        );
    }
    std::fs::copy(&notices, out.join("THIRD-PARTY-NOTICES.md"))?;
    std::fs::write(out.join("INSTALL.txt"), INSTALL)?;

    let mut files = Vec::new();
    files_under(&out, &mut files)?;
    let mut sums = String::new();
    for f in &files {
        let rel = f.strip_prefix(&out)?.to_string_lossy().replace('\\', "/");
        writeln!(sums, "{}  {rel}", sha256(f)?)?;
    }
    std::fs::write(out.join("SHA256SUMS"), &sums)?;
    println!("packaged {}", out.display());
    print!("{sums}");
    Ok(())
}

fn copy_tree(from: &Path, to: &Path) -> Res<()> {
    if from.is_dir() {
        std::fs::create_dir_all(to)?;
        for e in std::fs::read_dir(from)? {
            let e = e?;
            copy_tree(&e.path(), &to.join(e.file_name()))?;
        }
    } else {
        if let Some(d) = to.parent() {
            std::fs::create_dir_all(d)?;
        }
        std::fs::copy(from, to)?;
    }
    Ok(())
}

/// Copies a package into per-user plugin folders (or the folders given).
pub fn install(args: &Args) -> Res<()> {
    let from = PathBuf::from(args.get("--from").ok_or("--from <package directory> is required")?);
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let local = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
    let default_dir = |unix: &str, win: &str| -> Option<PathBuf> {
        if cfg!(windows) {
            local.as_ref().map(|l| l.join("Programs").join("Common").join(win))
        } else {
            home.as_ref().map(|h| h.join(unix))
        }
    };
    let clap_dir = args.get("--clap-dir").map(PathBuf::from).or_else(|| default_dir(".clap", "CLAP")).ok_or("no CLAP folder")?;
    let vst3_dir = args.get("--vst3-dir").map(PathBuf::from).or_else(|| default_dir(".vst3", "VST3")).ok_or("no VST3 folder")?;
    copy_tree(&from.join("Event Horizon.clap"), &clap_dir.join("Event Horizon.clap"))?;
    let bundle = vst3_dir.join("Event Horizon.vst3");
    if bundle.exists() {
        std::fs::remove_dir_all(&bundle)?;
    }
    copy_tree(&from.join("Event Horizon.vst3"), &bundle)?;
    println!("installed CLAP to {}", clap_dir.join("Event Horizon.clap").display());
    println!("installed VST3 to {}", bundle.display());
    Ok(())
}
