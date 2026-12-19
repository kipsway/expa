/// Опциональный Режим 2: пакетный движок `by-sonic/sonicdpi` (feature = "dpi-sonic").
///
/// Предупреждения:
/// - Лицензия кода sonicdpi: MIT OR Apache-2.0.
/// - WinDivert 2.2.2 (подключается динамически через `.dll`): LGPL-3 / GPL-2.
/// - На Windows требует прав администратора (UAC) и драйвер WinDivert; может
///   вызывать срабатывания антивирусов/EDR или конфликты с HVCI.
/// - Влияет на целевой трафик системы, а не только на PID браузера.
/// - Не является VPN и не обходит блокировки по IP или региону.
pub struct SonicDpiProcess {
    #[cfg(feature = "dpi-sonic")]
    child: std::process::Child,
}

impl SonicDpiProcess {
    #[cfg(feature = "dpi-sonic")]
    pub fn start(profile_path: Option<&str>) -> Result<Self, String> {
        let mut cmd = std::process::Command::new("sonicdpi.exe");
        if let Some(p) = profile_path {
            cmd.arg("--config").arg(p);
        }
        let child = cmd
            .spawn()
            .map_err(|err| format!("Не удалось запустить sonicdpi.exe (требуются права UAC и WinDivert): {err}"))?;
        Ok(Self { child })
    }

    #[cfg(not(feature = "dpi-sonic"))]
    pub fn start(_profile_path: Option<&str>) -> Result<Self, String> {
        Err("Режим SonicDPI выключен при сборке. Включите feature dpi-sonic.".to_string())
    }

    pub fn stop(&mut self) {
        #[cfg(feature = "dpi-sonic")]
        {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

impl Drop for SonicDpiProcess {
    fn drop(&mut self) {
        self.stop();
    }
}
