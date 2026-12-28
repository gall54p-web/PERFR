//! sensors - pembacaan suhu untuk dashboard web (v0.4.0).
//!
//! Dua sumber, urut: (1) LibreHardwareMonitor yang berjalan sebagai web
//! server lokal (data.json + Basic auth) - sama seperti yang dipakai
//! CekPC sebelumnya, (2) hwmon /sys di Linux. Tidak ada sumber -> daftar
//! kosong (suhu memang opsional; bukan kondisi error).

use serde_json::Value;

/// Satu entri suhu untuk dashboard.
#[derive(Clone, Debug, PartialEq)]
pub struct TempItem {
    pub label: String,
    pub value: f32,
}

/// Folder LHM dicari di sebelah exe lalu folder kerja.
fn lhm_config_paths() -> Vec<std::path::PathBuf> {
    let mut v = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            v.push(dir.join("LibreHardwareMonitor").join("LibreHardwareMonitor.config"));
        }
    }
    v.push(std::path::PathBuf::from("LibreHardwareMonitor").join(
        "LibreHardwareMonitor.config",
    ));
    v
}

/// Baca (port, user, pass) dari config LibreHardwareMonitor.
fn baca_lhm_config() -> Option<(u16, String, String)> {
    for p in lhm_config_paths() {
        let Ok(text) = std::fs::read_to_string(&p) else {
            continue
        };
        let mut atur: Vec<(String, String)> = Vec::new();
        for line in text.lines() {
            if let Some(kv) = parse_add_line(line) {
                atur.push(kv);
            }
        }
        let get = |k: &str| atur.iter().find(|(a, _)| a == k).map(|(_, b)| b.clone());
        let port = get("listenerPort").and_then(|v| v.parse::<u16>().ok())?;
        let user = get("authenticationUserName").unwrap_or_default();
        let pass = get("authenticationPassword").unwrap_or_default();
        return Some((port, user, pass));
    }
    None
}

fn parse_add_line(line: &str) -> Option<(String, String)> {
    let t = line.trim();
    if !t.contains("<add") {
        return None;
    }
    let key = t.split("key=").nth(1)?.split('"').nth(1)?.to_string();
    let val = t.split("value=").nth(1)?.split('"').nth(1)?.to_string();
    Some((key, val))
}

/// Base64 minimal untuk header Basic auth (tanpa dependensi tambahan).
fn base64(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in data.chunks(3) {
        let b = [
            chunk[0],
            chunk.get(1).copied().unwrap_or(0),
            chunk.get(2).copied().unwrap_or(0),
        ];
        let n = ((b[0] as u32) << 16) | ((b[1] as u32) << 8) | b[2] as u32;
        out.push(T[(n >> 18) as usize & 63] as char);
        out.push(T[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 { T[(n >> 6) as usize & 63] as char } else { '=' });
        out.push(if chunk.len() > 2 { T[n as usize & 63] as char } else { '=' });
    }
    out
}

/// Baca suhu dari web server LibreHardwareMonitor (localhost).
pub fn baca_suhu_lhm() -> Vec<TempItem> {
    let Some((port, user, pass)) = baca_lhm_config() else {
        return vec![]
    };
    let url = format!("http://127.0.0.1:{port}/data.json");
    let auth = base64(format!("{user}:{pass}").as_bytes());
    let resp = ureq::get(&url)
        .set("Authorization", &format!("Basic {auth}"))
        .timeout(std::time::Duration::from_secs(3))
        .call();
    let Ok(resp) = resp else {
        return vec![]
    };
    let Ok(data) = resp.into_json::<Value>() else {
        return vec![]
    };
    suhu_dari_lhm(&data)
}

/// Angka pertama dari teks; desimal koma (Windows bahasa Indonesia) atau titik.
fn angka_dari(s: &str) -> Option<f64> {
    let bersih = s.trim().replace(',', ".");
    let mut num = String::new();
    for c in bersih.chars() {
        if c.is_ascii_digit() || c == '.' || (c == '-' && num.is_empty()) {
            num.push(c);
        } else if !num.is_empty() {
            break;
        }
    }
    num.parse::<f64>().ok()
}

/// Ambil sensor suhu dari isi data.json milik LibreHardwareMonitor.
/// Urutan hasil: CPU dulu, lalu GPU, lalu lainnya (urutan tampilan).
fn suhu_dari_lhm(data: &Value) -> Vec<TempItem> {
    let mut hasil: Vec<(u8, TempItem)> = Vec::new();
    telusuri(data, "", 2, &mut hasil);
    hasil.sort_by_key(|(u, _)| *u);
    hasil.into_iter().map(|(_, t)| t).collect()
}

fn telusuri(node: &Value, hw: &str, urutan: u8, hasil: &mut Vec<(u8, TempItem)>) {
    let mut hw = hw.to_string();
    let mut urutan = urutan;
    if let Some(hid) = node.get("HardwareId").and_then(|h| h.as_str()) {
        urutan = if hid.contains("cpu") {
            0
        } else if hid.contains("gpu") {
            1
        } else {
            2
        };
        if let Some(t) = node.get("Text").and_then(|t| t.as_str()) {
            hw = t.to_string();
        }
    }
    let nama = node.get("Text").and_then(|t| t.as_str()).unwrap_or("Suhu");

    // batas/ambang bukan suhu yang sedang terukur
    let bukan_suhu = ["Limit", "Resolution", "Warning", "Critical", "Distance"];
    if node.get("Type").and_then(|t| t.as_str()) == Some("Temperature")
        && !bukan_suhu.iter().any(|k| nama.contains(k))
    {
        let raw = node
            .get("RawValue")
            .and_then(|v| v.as_str())
            .or_else(|| node.get("Value").and_then(|v| v.as_str()))
            .unwrap_or("");
        if let Some(v) = angka_dari(raw) {
            if (0.0..125.0).contains(&v) {
                // sensor yang tidak tersambung melapor 0 / 127 / minus
                let label = if nama.starts_with("Temperature") || nama.starts_with("Composite") {
                    // nama terlalu umum: awali dengan nama hardwarenya
                    format!(
                        "{} {}",
                        &hw.chars().take(20).collect::<String>(),
                        nama.replacen("Temperature", "", 1)
                    )
                } else {
                    nama.to_string()
                };
                let label: String = label.trim().chars().take(24).collect();
                hasil.push((urutan, TempItem { label, value: (v * 10.0).round() as f32 / 10.0 }));
            }
        }
    }
    for anak in node
        .get("Children")
        .and_then(|c| c.as_array())
        .into_iter()
        .flatten()
    {
        telusuri(anak, &hw, urutan, hasil);
    }
}

// ------------------------------------------------------------------
// Linux: hwmon /sys/class/hwmon
// ------------------------------------------------------------------

fn read_hwmon() -> Vec<TempItem> {
    let mut out = Vec::new();
    let Ok(dir) = std::fs::read_dir("/sys/class/hwmon") else {
        return out
    };
    for e in dir.flatten() {
        let base = e.path();
        let name = std::fs::read_to_string(base.join("name"))
            .map(|s| s.trim().to_string())
            .unwrap_or_default();
        let Ok(files) = std::fs::read_dir(&base) else {
            continue
        };
        for f in files.flatten() {
            let fname = f.file_name().to_string_lossy().to_string();
            if !fname.starts_with("temp") || !fname.ends_with("_input") {
                continue;
            }
            let Ok(raw) = std::fs::read_to_string(f.path()) else {
                continue
            };
            let Ok(milli) = raw.trim().parse::<f32>() else {
                continue
            };
            let v = milli / 1000.0;
            if !(0.0..125.0).contains(&v) {
                continue; // sensor tidak tersambung
            }
            let sub_label = std::fs::read_to_string(base.join(fname.replace("_input", "_label")))
                .map(|s| s.trim().to_string())
                .unwrap_or_default();
            let label = if sub_label.is_empty() {
                if name.is_empty() { "Suhu".to_string() } else { name.clone() }
            } else {
                format!("{name} {sub_label}")
            };
            out.push(TempItem { label, value: v });
        }
    }
    out
}

/// Baca semua suhu yang tersedia (LHM dulu, lalu hwmon di Linux).
pub fn read_temps() -> Vec<TempItem> {
    let lhm = baca_suhu_lhm();
    if !lhm.is_empty() {
        return lhm;
    }
    if cfg!(unix) {
        return read_hwmon();
    }
    vec![]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_minimal() {
        assert_eq!(base64(b"cekpc:x"), "Y2VrcGM6eA==");
        assert_eq!(base64(b"abcd"), "YWJjZA==");
    }

    #[test]
    fn parse_add_line_config_lhm() {
        let line = r#"  <add key="listenerPort" value="8085" />"#;
        assert_eq!(
            parse_add_line(line),
            Some(("listenerPort".to_string(), "8085".to_string()))
        );
        assert_eq!(parse_add_line("biasa saja"), None);
    }

    #[test]
    fn angka_dari_desimal_koma_dan_titik() {
        assert_eq!(angka_dari("38,0"), Some(38.0));
        assert_eq!(angka_dari("51.5"), Some(51.5));
        assert_eq!(angka_dari("62,4 C"), Some(62.4));
        assert_eq!(angka_dari(" "), None);
    }

    /// JSON LHM contoh: CPU dulu, lalu GPU, lalu SSD; desimal koma
    /// (Windows bahasa Indonesia) dan label ambang dibuang.
    #[test]
    fn suhu_dari_lhm_json() {
        let data: Value = serde_json::json!({
            "Text": "Sensor",
            "Children": [{
                "Text": "PC",
                "Children": [
                    {"Text": "Samsung SSD 970", "HardwareId": "/nvme/0", "Children": [
                        {"Text": "Temperatures", "Children": [
                            {"Text": "Temperature", "Type": "Temperature", "RawValue": "38,0"},
                            {"Text": "Warning Temperature", "Type": "Temperature", "RawValue": "85,0"},
                            {"Text": "Critical Temperature", "Type": "Temperature", "RawValue": "90,0"}
                        ]}
                    ]},
                    {"Text": "GeForce GTX", "HardwareId": "/gpu-nvidia/0", "Children": [
                        {"Text": "Temperatures", "Children": [
                            {"Text": "GPU Core", "Type": "Temperature", "RawValue": "51.5"}
                        ]}
                    ]},
                    {"Text": "Intel Core i5", "HardwareId": "/intelcpu/0", "Children": [
                        {"Text": "Temperatures", "Children": [
                            {"Text": "CPU Package", "Type": "Temperature", "RawValue": "62,4"},
                            {"Text": "CPU Core #1 Distance to TjMax", "Type": "Temperature", "RawValue": "40,0"},
                            {"Text": "CPU Total", "Type": "Load", "RawValue": "12,0"}
                        ]}
                    ]}
                ]
            }]
        });
        let hasil = suhu_dari_lhm(&data);
        assert_eq!(
            hasil,
            vec![
                TempItem { label: "CPU Package".into(), value: 62.4 },
                TempItem { label: "GPU Core".into(), value: 51.5 },
                TempItem { label: "Samsung SSD 970".into(), value: 38.0 },
            ]
        );
    }
}
