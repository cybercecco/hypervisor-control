//! Proxmox VE performance data: `GET <node or guest>/rrddata?timeframe=..&cf=AVERAGE`.
//!
//! Archives (pve2 RRD): `hour` = 1 min steps (70 rows), `day` = 30 min steps.
//! Node rows: cpu (0..1), memused, memtotal, netin, netout (bytes/s).
//! Guest rows: cpu (0..1), mem, maxmem, netin, netout, diskread, diskwrite (bytes/s).
//! A field missing from a row (no data for that minute) becomes NaN.

use crate::xenapi::rrd::RrdPoint;
use serde_json::Value;

const MIB: f64 = 1024.0 * 1024.0;

/// `hour` covers the last 70 minutes at 1 min, `day` the last ~35 h at 30 min.
pub fn timeframe_for(range_secs: u64) -> &'static str {
    if range_secs <= 3600 + 600 {
        "hour"
    } else {
        "day"
    }
}

fn num(v: &Value, k: &str) -> Option<f64> {
    let x = match v.get(k)? {
        Value::Number(n) => n.as_f64()?,
        Value::String(s) => s.parse().ok()?,
        _ => return None,
    };
    x.is_finite().then_some(x)
}

fn sum(v: &Value, a: &str, b: &str) -> f32 {
    match (num(v, a), num(v, b)) {
        (None, None) => f32::NAN,
        (x, y) => ((x.unwrap_or(0.0) + y.unwrap_or(0.0)) / MIB) as f32,
    }
}

/// Rows at or after `start` (Unix seconds), oldest first.
pub fn parse_rrddata(data: &Value, is_host: bool, start: u64) -> Vec<RrdPoint> {
    let mut out: Vec<RrdPoint> = data
        .as_array()
        .map(|a| a.as_slice())
        .unwrap_or(&[])
        .iter()
        .filter_map(|r| {
            let t = num(r, "time")? as u64;
            if t < start {
                return None;
            }
            let (used, total) = if is_host { ("memused", "memtotal") } else { ("mem", "maxmem") };
            let one = |k: &str| num(r, k).map(|x| (x / MIB) as f32).unwrap_or(f32::NAN);
            Some(RrdPoint {
                t,
                cpu_pct: num(r, "cpu").map(|c| (c * 100.0) as f32).unwrap_or(f32::NAN),
                mem_used_bytes: num(r, used).map(|x| x as f32).unwrap_or(f32::NAN),
                mem_total_bytes: num(r, total).map(|x| x as f32).unwrap_or(f32::NAN),
                net_mb: sum(r, "netin", "netout"),
                // Nodes report no disk throughput in their RRD
                disk_mb: if is_host { f32::NAN } else { sum(r, "diskread", "diskwrite") },
                net_rx_mb: one("netin"),
                net_tx_mb: one("netout"),
                disk_read_mb: if is_host { f32::NAN } else { one("diskread") },
                disk_write_mb: if is_host { f32::NAN } else { one("diskwrite") },
                load: if is_host { num(r, "loadavg").map(|x| x as f32).unwrap_or(f32::NAN) } else { f32::NAN },
                cpus: num(r, "maxcpu").map(|x| x as u32).unwrap_or(0),
                // Proxmox keeps only totals in its RRD
                parts: Vec::new(),
            })
        })
        .collect();
    out.sort_by_key(|p| p.t);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn guest_rows() {
        let d = json!([
            {"time": 120, "cpu": 0.5, "mem": 1048576, "maxmem": 2097152, "netin": 1048576, "netout": 1048576, "diskread": 0, "diskwrite": 3145728},
            {"time": 60, "cpu": 0.25},
            {"time": 0, "cpu": 1.0}
        ]);
        let p = parse_rrddata(&d, false, 30);
        assert_eq!(p.len(), 2);
        assert_eq!(p[0].t, 60);
        assert!((p[0].cpu_pct - 25.0).abs() < 1e-3);
        assert!(p[0].net_mb.is_nan());
        assert!((p[1].net_mb - 2.0).abs() < 1e-3);
        assert!((p[1].disk_mb - 3.0).abs() < 1e-3);
        assert_eq!(p[1].mem_total_bytes, 2097152.0);
    }

    #[test]
    fn node_rows_and_timeframe() {
        let d = json!([{"time": 10, "cpu": "0.1", "memused": 5, "memtotal": 10, "netin": 0, "netout": 0}]);
        let p = parse_rrddata(&d, true, 0);
        assert!((p[0].cpu_pct - 10.0).abs() < 1e-3);
        assert_eq!(p[0].mem_used_bytes, 5.0);
        assert!(p[0].disk_mb.is_nan());
        let d = json!([{"time": 10, "loadavg": 0.75, "maxcpu": 8, "netin": 1048576, "netout": 2097152}]);
        let p = parse_rrddata(&d, true, 0);
        assert_eq!((p[0].load, p[0].cpus), (0.75, 8));
        assert!((p[0].net_rx_mb - 1.0).abs() < 1e-3 && (p[0].net_tx_mb - 2.0).abs() < 1e-3);
        assert_eq!(timeframe_for(600), "hour");
        assert_eq!(timeframe_for(3600), "hour");
        assert_eq!(timeframe_for(7200), "day");
    }
}
