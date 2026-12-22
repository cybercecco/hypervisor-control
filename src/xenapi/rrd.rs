//! Round-robin database (RRD) metrics: `GET /rrd_updates` on a host, as XenCenter does
//! (XenAdmin/Controls/CustomDataGraph/ArchiveMaintainer.cs), but with `json=true`.

/// One aggregated row. A metric the server did not report is NaN.
#[derive(Debug, Clone)]
pub struct RrdPoint {
    pub t: u64,
    pub cpu_pct: f32,
    pub mem_used_bytes: f32,
    pub mem_total_bytes: f32,
    pub net_mb: f32,
    pub disk_mb: f32,
    /// Network received / sent, MiB/s
    pub net_rx_mb: f32,
    pub net_tx_mb: f32,
    /// Disk read / written, MiB/s
    pub disk_read_mb: f32,
    pub disk_write_mb: f32,
    /// Host load average (NaN for guests or when not reported)
    pub load: f32,
    /// CPUs averaged in `cpu_pct` (0 = unknown)
    pub cpus: u32,
    /// Per-entity values for split charts: ("cpu:3", %), ("rx:eth0" / "tx:eth0", MiB/s),
    /// ("read:xvda" / "write:xvda", MiB/s); host disks are SR uuid prefixes
    pub parts: Vec<(String, f32)>,
}

impl RrdPoint {
    /// A row at `t` with every metric missing.
    pub fn empty(t: u64) -> Self {
        let n = f32::NAN;
        RrdPoint { t, cpu_pct: n, mem_used_bytes: n, mem_total_bytes: n, net_mb: n, disk_mb: n, net_rx_mb: n, net_tx_mb: n, disk_read_mb: n, disk_write_mb: n, load: n, cpus: 0, parts: Vec::new() }
    }

    /// Value of one part ("rx:eth0"), NaN when missing.
    pub fn part(&self, key: &str) -> f32 {
        self.parts.iter().find(|(k, _)| k == key).map(|(_, v)| *v).unwrap_or(f32::NAN)
    }
}

/// RRD archive step used for a window of `range_secs`
/// (the server keeps 5 s for 10 min, 1 min for 2 h, 1 h for a week).
pub fn interval_for_range(range_secs: u64) -> u64 {
    if range_secs <= 600 {
        5
    } else if range_secs <= 7200 {
        60
    } else {
        3600
    }
}

fn pct_encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{:02X}", b));
        }
    }
    out
}

/// URL of the `rrd_updates` request for a host or a VM, served by `host_address`.
pub fn build_url(host_address: &str, session: &str, start: u64, interval: u64, is_host: bool, uuid: &str) -> String {
    let target = if is_host { "host=true".to_string() } else { format!("vm_uuid={}", pct_encode(uuid)) };
    format!(
        "https://{}/rrd_updates?session_id={}&start={}&cf=AVERAGE&interval={}&{}&json=true",
        host_address,
        pct_encode(session),
        start,
        interval,
        target
    )
}

/// Turn relaxed JSON (bare object keys, bare NaN / Infinity) into strict JSON.
/// String contents are copied untouched.
fn relaxed_to_json(src: &str) -> String {
    let b = src.as_bytes();
    let mut out = String::with_capacity(src.len() + src.len() / 8);
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        if c == b'"' {
            // copy a string literal, honouring escapes
            let start = i;
            i += 1;
            while i < b.len() && b[i] != b'"' {
                i += if b[i] == b'\\' { 2 } else { 1 };
            }
            i = (i + 1).min(b.len());
            out.push_str(&src[start..i]);
        } else if c.is_ascii_alphabetic() || c == b'_' {
            let start = i;
            while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_') {
                i += 1;
            }
            let word = &src[start..i];
            let mut j = i;
            while j < b.len() && b[j].is_ascii_whitespace() {
                j += 1;
            }
            if j < b.len() && b[j] == b':' {
                out.push('"');
                out.push_str(word);
                out.push('"');
            } else {
                match word {
                    "NaN" | "Infinity" | "nan" | "inf" => {
                        // "-Infinity": drop the sign already written
                        if out.ends_with('-') {
                            out.pop();
                        }
                        out.push_str("null");
                    }
                    _ => out.push_str(word),
                }
            }
        } else {
            out.push(c as char);
            i += 1;
        }
    }
    out
}

const MIB: f64 = 1024.0 * 1024.0;

fn num(v: &serde_json::Value) -> Option<f64> {
    let x = match v {
        serde_json::Value::Number(n) => n.as_f64()?,
        serde_json::Value::String(s) => s.parse::<f64>().ok()?,
        _ => return None,
    };
    x.is_finite().then_some(x)
}

/// Parse the JSON body of `rrd_updates` into rows sorted by time (oldest first).
pub fn parse_rrd_updates(body: &str, is_host: bool) -> Result<Vec<RrdPoint>, String> {
    // XCP-ng 8.2 (xcp-rrdd) emits JavaScript-style objects with unquoted keys
    // (`{meta: {start: 1, ...}}`) and bare NaN/Infinity: normalize before parsing.
    let v: serde_json::Value = match serde_json::from_str(body) {
        Ok(v) => v,
        Err(e) => serde_json::from_str(&relaxed_to_json(body)).map_err(|_| format!("rrd_updates: invalid JSON: {}", e))?,
    };
    let legend = v
        .pointer("/meta/legend")
        .and_then(|l| l.as_array())
        .ok_or("rrd_updates: no legend in response")?;
    // legend entry: "AVERAGE:host:<uuid>:cpu0" -> metric name is the 4th field
    let names: Vec<String> = legend
        .iter()
        .map(|l| l.as_str().unwrap_or("").splitn(4, ':').nth(3).unwrap_or("").to_string())
        .collect();
    let rows = v.get("data").and_then(|d| d.as_array()).ok_or("rrd_updates: no data in response")?;

    let mut out = Vec::with_capacity(rows.len());
    for row in rows {
        let t = row.get("t").and_then(|t| t.as_u64()).unwrap_or(0);
        let vals = match row.get("values").and_then(|x| x.as_array()) {
            Some(x) => x,
            None => continue,
        };
        let (mut cpu_sum, mut cpu_n) = (0.0f64, 0u32);
        let (mut rx, mut tx, mut net_seen) = (0.0f64, 0.0f64, false);
        let (mut rd, mut wr, mut disk_seen) = (0.0f64, 0.0f64, false);
        let mut load = f64::NAN;
        let mut parts: Vec<(String, f32)> = Vec::new();
        let (mut mem, mut mem_total_kib, mut mem_free_kib, mut mem_internal_free) = (None, None, None, None);
        for (name, val) in names.iter().zip(vals) {
            let Some(x) = num(val) else { continue };
            if let Some(n) = name.strip_prefix("cpu") {
                if !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()) {
                    cpu_sum += x;
                    cpu_n += 1;
                    parts.push((format!("cpu:{}", n), (x * 100.0) as f32));
                }
            } else if name == "memory" {
                mem = Some(x);
            } else if name == "memory_total_kib" {
                mem_total_kib = Some(x);
            } else if name == "memory_free_kib" {
                mem_free_kib = Some(x);
            } else if name == "memory_internal_free" {
                mem_internal_free = Some(x);
            } else if name == "loadavg" {
                load = x;
            } else if name.starts_with(if is_host { "pif_" } else { "vif_" }) && name.ends_with("_rx") {
                // Host PIFs: skip the aggregate "pif_aggr_*" to avoid counting twice
                if !name.starts_with("pif_aggr") {
                    rx += x;
                    net_seen = true;
                    parts.push((format!("rx:{}", &name[4..name.len() - 3]), (x / MIB) as f32));
                }
            } else if name.starts_with(if is_host { "pif_" } else { "vif_" }) && name.ends_with("_tx") {
                if !name.starts_with("pif_aggr") {
                    tx += x;
                    net_seen = true;
                    parts.push((format!("tx:{}", &name[4..name.len() - 3]), (x / MIB) as f32));
                }
            } else if is_host {
                // reported in MiB/s
                if let Some(sr) = name.strip_prefix("io_throughput_read_") {
                    rd += x * MIB;
                    disk_seen = true;
                    parts.push((format!("read:{}", sr), x as f32));
                } else if let Some(sr) = name.strip_prefix("io_throughput_write_") {
                    wr += x * MIB;
                    disk_seen = true;
                    parts.push((format!("write:{}", sr), x as f32));
                }
            } else if let Some(dev) = name.strip_prefix("vbd_").and_then(|n| n.strip_suffix("_read")) {
                rd += x;
                disk_seen = true;
                parts.push((format!("read:{}", dev), (x / MIB) as f32));
            } else if let Some(dev) = name.strip_prefix("vbd_").and_then(|n| n.strip_suffix("_write")) {
                wr += x;
                disk_seen = true;
                parts.push((format!("write:{}", dev), (x / MIB) as f32));
            }
        }
        let (mem_used, mem_total) = if is_host {
            match (mem_total_kib, mem_free_kib) {
                (Some(t), Some(f)) => ((t - f) * 1024.0, t * 1024.0),
                _ => (f64::NAN, f64::NAN),
            }
        } else {
            match (mem, mem_internal_free) {
                (Some(m), Some(f)) => ((m - f * 1024.0).max(0.0), m),
                (Some(m), None) => (m, m),
                _ => (f64::NAN, f64::NAN),
            }
        };
        out.push(RrdPoint {
            t,
            cpu_pct: if cpu_n > 0 { (cpu_sum / cpu_n as f64 * 100.0) as f32 } else { f32::NAN },
            mem_used_bytes: mem_used as f32,
            mem_total_bytes: mem_total as f32,
            net_mb: if net_seen { ((rx + tx) / MIB) as f32 } else { f32::NAN },
            disk_mb: if disk_seen { ((rd + wr) / MIB) as f32 } else { f32::NAN },
            net_rx_mb: if net_seen { (rx / MIB) as f32 } else { f32::NAN },
            net_tx_mb: if net_seen { (tx / MIB) as f32 } else { f32::NAN },
            disk_read_mb: if disk_seen { (rd / MIB) as f32 } else { f32::NAN },
            disk_write_mb: if disk_seen { (wr / MIB) as f32 } else { f32::NAN },
            load: load as f32,
            cpus: cpu_n,
            parts,
        });
    }
    out.sort_by_key(|p| p.t);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_rows_are_aggregated_and_sorted() {
        let body = r#"{"meta":{"start":0,"step":5,"end":10,"rows":2,"columns":7,"legend":[
            "AVERAGE:host:u:cpu0","AVERAGE:host:u:cpu1","AVERAGE:host:u:memory_total_kib",
            "AVERAGE:host:u:memory_free_kib","AVERAGE:host:u:pif_eth0_rx","AVERAGE:host:u:pif_eth0_tx",
            "AVERAGE:host:u:io_throughput_read_sr1"]},
          "data":[{"t":10,"values":[0.5,0.3,8388608,4194304,1048576,1048576,2]},
                  {"t":5,"values":[0.1,null,8388608,4194304,0,0,"NaN"]}]}"#;
        let p = parse_rrd_updates(body, true).unwrap();
        assert_eq!(p.len(), 2);
        assert_eq!(p[0].t, 5);
        assert!((p[0].cpu_pct - 10.0).abs() < 1e-3);
        assert!(p[0].disk_mb.is_nan());
        assert!((p[1].cpu_pct - 40.0).abs() < 1e-3);
        assert_eq!(p[1].mem_used_bytes, 4194304.0 * 1024.0);
        assert!((p[1].net_mb - 2.0).abs() < 1e-3);
        assert!((p[1].disk_mb - 2.0).abs() < 1e-3);
        assert!((p[1].net_rx_mb - 1.0).abs() < 1e-3 && (p[1].net_tx_mb - 1.0).abs() < 1e-3);
        assert!((p[1].disk_read_mb - 2.0).abs() < 1e-3 && p[1].disk_write_mb.abs() < 1e-3);
        assert_eq!(p[1].cpus, 2);
        assert!((p[1].part("cpu:1") - 30.0).abs() < 1e-3 && (p[1].part("rx:eth0") - 1.0).abs() < 1e-3);
        assert!((p[1].part("read:sr1") - 2.0).abs() < 1e-3 && p[1].part("rx:aggr").is_nan());
        assert!(p[1].load.is_nan());
    }

    #[test]
    fn relaxed_json_from_xcp_ng_8_2() {
        let body = r#"{meta: {start: 0, step: 5, end: 5, rows: 1, columns: 2,
            legend: ["AVERAGE:vm:u:cpu0", "AVERAGE:vm:u:memory"]},
            data: [{t: 5, values: [0.25, NaN]}, {t: 0, values: [-Infinity, 1.0E9]}]}"#;
        let p = parse_rrd_updates(body, false).unwrap();
        assert_eq!(p.len(), 2);
        assert_eq!(p[1].t, 5);
        assert!((p[1].cpu_pct - 25.0).abs() < 1e-3);
        // keys inside strings stay untouched
        assert_eq!(relaxed_to_json(r#"{a: "x: y", b: NaN}"#), r#"{"a": "x: y", "b": null}"#);
    }

    #[test]
    fn vm_uses_vif_and_vbd() {
        let body = r#"{"meta":{"legend":["AVERAGE:vm:u:cpu0","AVERAGE:vm:u:memory","AVERAGE:vm:u:memory_internal_free",
            "AVERAGE:vm:u:vif_0_rx","AVERAGE:vm:u:vbd_xvda_read","AVERAGE:vm:u:vbd_xvda_write"]},
          "data":[{"t":1,"values":[0.25,2147483648,1048576,1048576,524288,524288]}]}"#;
        let p = parse_rrd_updates(body, false).unwrap();
        assert!((p[0].cpu_pct - 25.0).abs() < 1e-3);
        assert_eq!(p[0].mem_total_bytes, 2147483648.0);
        assert_eq!(p[0].mem_used_bytes, 2147483648.0 - 1048576.0 * 1024.0);
        assert!((p[0].net_mb - 1.0).abs() < 1e-3);
        assert!((p[0].disk_mb - 1.0).abs() < 1e-3);
        assert!((p[0].part("rx:0") - 1.0).abs() < 1e-3 && (p[0].part("write:xvda") - 0.5).abs() < 1e-3);
    }

    #[test]
    fn url_is_encoded() {
        let u = build_url("10.0.0.1", "OpaqueRef:ab-c", 100, 5, false, "uu-id");
        assert_eq!(u, "https://10.0.0.1/rrd_updates?session_id=OpaqueRef%3Aab-c&start=100&cf=AVERAGE&interval=5&vm_uuid=uu-id&json=true");
    }

    #[test]
    fn intervals() {
        assert_eq!(interval_for_range(600), 5);
        assert_eq!(interval_for_range(3600), 60);
        assert_eq!(interval_for_range(86400), 3600);
    }
}
