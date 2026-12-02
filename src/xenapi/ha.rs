//! Pool High Availability (HA) management over XenAPI.
//!
//! Mirrors what XenCenter does in its HA wizard:
//! 1. apply the per-VM protection settings (restart priority, order, start delay),
//! 2. `pool.enable_ha` with the chosen heartbeat SR (long-running: done as an Async task),
//! 3. `pool.set_ha_host_failures_to_tolerate`.

use super::{call_async_wait, execute_call};
use serde_json::{json, Value};

/// Per-VM HA protection settings.
#[derive(Debug, Clone, PartialEq)]
pub struct HaVmSetting {
    pub vm_ref: String,
    /// "restart", "best-effort" or "" (do not restart)
    pub priority: String,
    pub order: i64,
    pub start_delay: i64,
}

/// Valid XenAPI restart priorities.
pub fn is_valid_priority(p: &str) -> bool {
    matches!(p, "restart" | "best-effort" | "")
}

/// Apply restart priority / order / start delay to each VM.
/// Returns the list of per-VM errors (empty on full success).
pub fn apply_vm_settings(url: &str, sess: &str, req: &mut u64, settings: &[HaVmSetting]) -> Vec<String> {
    let mut errors = Vec::new();
    for s in settings {
        if !is_valid_priority(&s.priority) {
            errors.push(format!("{}: invalid restart priority '{}'", s.vm_ref, s.priority));
            continue;
        }
        let calls: [(&str, Value); 3] = [
            ("VM.set_ha_restart_priority", json!(s.priority)),
            ("VM.set_order", json!(s.order.max(0))),
            ("VM.set_start_delay", json!(s.start_delay.max(0))),
        ];
        for (method, value) in calls {
            *req += 1;
            if let Err(e) = execute_call(url, method, vec![json!(sess), json!(s.vm_ref), value], *req) {
                errors.push(format!("{} on {}: {}", method, s.vm_ref, e));
            }
        }
    }
    errors
}

/// Maximum number of host failures the pool can tolerate.
/// With `config` (VM ref -> priority) it computes the hypothetical value for those settings.
pub fn compute_max_failures(url: &str, sess: &str, req: &mut u64, config: &[(String, String)]) -> Result<i64, String> {
    *req += 1;
    let v = if config.is_empty() {
        execute_call(url, "pool.ha_compute_max_host_failures_to_tolerate", vec![json!(sess)], *req)?
    } else {
        let map: serde_json::Map<String, Value> = config
            .iter()
            .filter(|(_, p)| !p.is_empty())
            .map(|(vm, p)| (vm.clone(), json!(p)))
            .collect();
        execute_call(
            url,
            "pool.ha_compute_hypothetical_max_host_failures_to_tolerate",
            vec![json!(sess), Value::Object(map)],
            *req,
        )?
    };
    value_to_i64(&v).ok_or_else(|| format!("unexpected result: {}", v))
}

fn value_to_i64(v: &Value) -> Option<i64> {
    v.as_i64().or_else(|| v.as_str().and_then(|s| s.trim().parse().ok()))
}

pub fn enable(
    url: &str,
    sess: &str,
    req: &mut u64,
    pool_ref: &str,
    heartbeat_sr: &str,
    failures_to_tolerate: i64,
    settings: &[HaVmSetting],
) -> Result<Vec<String>, String> {
    if heartbeat_sr.is_empty() {
        return Err("no heartbeat SR selected".into());
    }
    let warnings = apply_vm_settings(url, sess, req, settings);

    // Enabling HA arms the heartbeat on every host: it can take minutes.
    call_async_wait(url, sess, req, "Async.pool.enable_ha", vec![json!([heartbeat_sr]), json!({})], 900)?;

    *req += 1;
    execute_call(
        url,
        "pool.set_ha_host_failures_to_tolerate",
        vec![json!(sess), json!(pool_ref), json!(failures_to_tolerate.max(0))],
        *req,
    )
    .map_err(|e| format!("HA enabled, but setting failures to tolerate failed: {}", e))?;
    Ok(warnings)
}

pub fn disable(url: &str, sess: &str, req: &mut u64) -> Result<(), String> {
    call_async_wait(url, sess, req, "Async.pool.disable_ha", vec![], 900).map(|_| ())
}

pub fn set_failures(url: &str, sess: &str, req: &mut u64, pool_ref: &str, n: i64) -> Result<(), String> {
    *req += 1;
    execute_call(
        url,
        "pool.set_ha_host_failures_to_tolerate",
        vec![json!(sess), json!(pool_ref), json!(n.max(0))],
        *req,
    )
    .map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_priorities() {
        assert!(is_valid_priority("restart"));
        assert!(is_valid_priority("best-effort"));
        assert!(is_valid_priority(""));
        assert!(!is_valid_priority("always_run"));
    }

    #[test]
    fn test_value_to_i64() {
        assert_eq!(value_to_i64(&json!(2)), Some(2));
        assert_eq!(value_to_i64(&json!("3")), Some(3));
        assert_eq!(value_to_i64(&json!(null)), None);
    }
}
