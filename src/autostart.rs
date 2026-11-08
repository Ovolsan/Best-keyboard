//! Запуск вместе с Windows через планировщик задач.
//!
//! Программу, которая требует прав администратора, Windows не запускает из обычного
//! автозапуска (раздел Run в реестре), а задача с «наивысшими правами» стартует при входе
//! без запроса UAC.

use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};

const TASK: &str = "Best keyboard";
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

fn schtasks(args: &[&str]) -> Result<(), String> {
    let out = Command::new("schtasks")
        .args(args)
        .stdin(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|e| format!("schtasks не запустился: {e}"))?;
    if out.status.success() {
        Ok(())
    } else {
        // schtasks пишет в кодировке консоли — показываем как получится.
        let text = String::from_utf8_lossy(&out.stderr).trim().to_string();
        Err(if text.is_empty() { format!("schtasks завершился с кодом {:?}", out.status.code()) } else { text })
    }
}

pub fn enabled() -> bool {
    schtasks(&["/Query", "/TN", TASK]).is_ok()
}

pub fn enable(exe: &Path, config: &Path) -> Result<(), String> {
    let user = match (std::env::var("USERDOMAIN"), std::env::var("USERNAME")) {
        (Ok(d), Ok(u)) => format!("{d}\\{u}"),
        (_, Ok(u)) => u,
        _ => return Err("не удалось узнать имя пользователя".into()),
    };
    let dir = exe.parent().unwrap_or(Path::new("."));
    let xml = TASK_XML
        .replace("{user}", &escape(&user))
        .replace("{exe}", &escape(&exe.display().to_string()))
        .replace("{config}", &escape(&config.display().to_string()))
        .replace("{dir}", &escape(&dir.display().to_string()));
    let path = std::env::temp_dir().join("best-keyboard-task.xml");
    // Планировщик ждёт XML в UTF-16 с меткой порядка байтов.
    let mut bytes = vec![0xFF, 0xFE];
    bytes.extend(xml.encode_utf16().flat_map(u16::to_le_bytes));
    std::fs::write(&path, bytes).map_err(|e| format!("не удалось записать {}: {e}", path.display()))?;
    let res = schtasks(&["/Create", "/TN", TASK, "/XML", &path.display().to_string(), "/F"]);
    let _ = std::fs::remove_file(&path);
    res
}

pub fn disable() -> Result<(), String> {
    schtasks(&["/Delete", "/TN", TASK, "/F"])
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

const TASK_XML: &str = r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo>
    <Description>Экранная клавиатура Best keyboard</Description>
  </RegistrationInfo>
  <Triggers>
    <LogonTrigger>
      <Enabled>true</Enabled>
      <UserId>{user}</UserId>
      <Delay>PT3S</Delay>
    </LogonTrigger>
  </Triggers>
  <Principals>
    <Principal id="Author">
      <UserId>{user}</UserId>
      <LogonType>InteractiveToken</LogonType>
      <RunLevel>HighestAvailable</RunLevel>
    </Principal>
  </Principals>
  <Settings>
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <AllowHardTerminate>true</AllowHardTerminate>
    <StartWhenAvailable>false</StartWhenAvailable>
    <IdleSettings>
      <StopOnIdleEnd>false</StopOnIdleEnd>
      <RestartOnIdle>false</RestartOnIdle>
    </IdleSettings>
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>
    <Priority>4</Priority>
  </Settings>
  <Actions Context="Author">
    <Exec>
      <Command>{exe}</Command>
      <Arguments>--config "{config}"</Arguments>
      <WorkingDirectory>{dir}</WorkingDirectory>
    </Exec>
  </Actions>
</Task>
"#;
