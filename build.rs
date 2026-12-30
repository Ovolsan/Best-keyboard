//! Вшивает в exe манифест Windows: уровень прав, масштаб экрана, поддерживаемые версии.

use std::env;
use std::fs;
use std::path::PathBuf;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    // Администратор нужен только готовой программе. Отладочная сборка и тесты (Cargo вшивает
    // ресурс и в них) запускаются обычным пользователем, иначе их не запустить из терминала.
    let elevate = env::var_os("CARGO_FEATURE_ELEVATE").is_some() && env::var("PROFILE").as_deref() == Ok("release");
    let level = if elevate { "requireAdministrator" } else { "asInvoker" };
    println!("cargo:rerun-if-env-changed=PROFILE");
    let out = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"));
    let manifest = out.join("app.manifest");
    let rc = out.join("app.rc");
    let obj = out.join("app-res.o");

    fs::write(&manifest, MANIFEST.replace("{level}", level)).expect("манифест");
    let path = manifest.display().to_string().replace('\\', "/");
    // Значок программы (файл exe, панель задач, трей): assets/icon.ico, нарисован из assets/icon.svg.
    let ico = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR")).join("assets").join("icon.ico");
    println!("cargo:rerun-if-changed={}", ico.display());
    let ico = ico.display().to_string().replace('\\', "/");
    fs::write(&rc, format!("1 24 \"{path}\"\n1 ICON \"{ico}\"\n")).expect("app.rc");

    let windres = env::var("WINDRES").unwrap_or_else(|_| "windres".into());
    let status = Command::new(&windres)
        .arg(&rc)
        .args(["-O", "coff", "-o"])
        .arg(&obj)
        .status()
        .unwrap_or_else(|e| panic!("не запустился {windres} (он есть в w64devkit): {e}"));
    assert!(status.success(), "{windres} не собрал ресурсы");
    println!("cargo:rustc-link-arg-bins={}", obj.display());
}

const MANIFEST: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <assemblyIdentity type="win32" name="Ovolsan.BestKeyboard" version="0.2.0.0"/>
  <trustInfo xmlns="urn:schemas-microsoft-com:asm.v3">
    <security>
      <requestedPrivileges>
        <requestedExecutionLevel level="{level}" uiAccess="false"/>
      </requestedPrivileges>
    </security>
  </trustInfo>
  <compatibility xmlns="urn:schemas-microsoft-com:compatibility.v1">
    <application>
      <supportedOS Id="{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}"/>
    </application>
  </compatibility>
  <application xmlns="urn:schemas-microsoft-com:asm.v3">
    <windowsSettings>
      <dpiAwareness xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">PerMonitorV2</dpiAwareness>
    </windowsSettings>
  </application>
</assembly>
"#;
