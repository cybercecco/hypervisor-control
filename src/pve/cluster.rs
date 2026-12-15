//! Proxmox cluster administration: users, groups, roles, ACLs and API tokens,
//! HA groups (and PVE 9 HA rules), SDN, metric servers, notifications,
//! resource mappings, cluster log and datacenter options.

use super::admin::{arr, flag, num, st, Call, Method, Query};
use super::api::enc;
use serde_json::Value;

fn q(key: &str, path: &str) -> Query {
    Query { key: key.into(), path: path.into() }
}

fn ident(s: &str) -> bool {
    !s.is_empty() && s.len() <= 64 && s.chars().next().map(|c| c.is_ascii_alphabetic()).unwrap_or(false) && s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

// ---------------------------------------------------------------- access

pub fn q_users() -> Query {
    q("users", "/access/users?full=1")
}
pub fn q_groups() -> Query {
    q("groups", "/access/groups")
}
pub fn q_roles() -> Query {
    q("roles", "/access/roles")
}
pub fn q_acl() -> Query {
    q("acl", "/access/acl")
}
pub fn q_realms() -> Query {
    q("realms", "/access/domains")
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Token {
    pub id: String,
    pub privsep: bool,
    pub expire: u64,
    pub comment: String,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct User {
    pub id: String,
    pub enabled: bool,
    pub expire: u64,
    pub name: String,
    pub email: String,
    pub groups: String,
    pub comment: String,
    pub tokens: Vec<Token>,
}

pub fn parse_users(v: &Value) -> Vec<User> {
    let mut out: Vec<User> = arr(v)
        .iter()
        .map(|e| User {
            id: st(e, "userid"),
            enabled: e.get("enable").map(|_| flag(e, "enable")).unwrap_or(true),
            expire: num(e, "expire"),
            name: format!("{} {}", st(e, "firstname"), st(e, "lastname")).trim().to_string(),
            email: st(e, "email"),
            groups: match e.get("groups") {
                Some(Value::Array(a)) => a.iter().filter_map(|g| g.as_str()).collect::<Vec<_>>().join(","),
                _ => st(e, "groups"),
            },
            comment: st(e, "comment"),
            tokens: arr(e.get("tokens").unwrap_or(&Value::Null))
                .iter()
                .map(|t| Token { id: st(t, "tokenid"), privsep: t.get("privsep").map(|_| flag(t, "privsep")).unwrap_or(true), expire: num(t, "expire"), comment: st(t, "comment") })
                .collect(),
        })
        .filter(|u| !u.id.is_empty())
        .collect();
    out.sort_by(|a, b| a.id.cmp(&b.id));
    out
}

pub fn valid_userid(u: &str) -> bool {
    let Some((name, realm)) = u.split_once('@') else { return false };
    !name.is_empty() && !realm.is_empty() && !u.contains(['!', ' ', ':', '/']) && ident(realm)
}

/// New user. The password is only allowed for the `pve` realm (pam users must exist on the nodes).
pub fn create_user(userid: &str, password: &str, email: &str, groups: &str, comment: &str) -> Result<Call, String> {
    let userid = userid.trim();
    if !valid_userid(userid) {
        return Err("user ids are name@realm (e.g. mario@pve)".into());
    }
    let mut p: Vec<(&str, String)> = vec![("userid", userid.to_string()), ("enable", "1".into())];
    if !password.is_empty() {
        if !userid.ends_with("@pve") {
            return Err("a password can be set here only for the pve realm".into());
        }
        if password.chars().count() < 8 {
            return Err("the password needs at least 8 characters".into());
        }
        p.push(("password", password.to_string()));
    }
    for (k, v) in [("email", email), ("groups", groups), ("comment", comment)] {
        if !v.trim().is_empty() {
            p.push((k, v.trim().to_string()));
        }
    }
    Ok(Call::new(format!("New user {}", userid), Method::Post, "/access/users", p).then(q_users()))
}

pub fn user_enable(userid: &str, enable: bool) -> Call {
    Call::new(format!("User {} {}", userid, if enable { "enabled" } else { "disabled" }), Method::Put, format!("/access/users/{}", enc(userid)), vec![("enable", if enable { "1" } else { "0" }.into())]).then(q_users())
}

pub fn user_delete(userid: &str, current: &str) -> Result<Call, String> {
    if userid == "root@pam" {
        return Err("root@pam cannot be deleted".into());
    }
    if userid == current {
        return Err("this is the account the console is logged in with".into());
    }
    Ok(Call::new(format!("Delete user {}", userid), Method::Delete, format!("/access/users/{}", enc(userid)), vec![]).then(q_users()).then(q_acl()))
}

/// New API token; its secret arrives once as `PveData { key: "token-secret" }`.
pub fn token_create(userid: &str, tokenid: &str, privsep: bool, comment: &str) -> Result<Call, String> {
    if !ident(tokenid) {
        return Err("token id: a letter, then letters, digits, - _ .".into());
    }
    let mut p: Vec<(&str, String)> = vec![("privsep", if privsep { "1" } else { "0" }.into())];
    if !comment.trim().is_empty() {
        p.push(("comment", comment.trim().to_string()));
    }
    Ok(Call::new(format!("New API token {}!{}", userid, tokenid), Method::Post, format!("/access/users/{}/token/{}", enc(userid), enc(tokenid)), p).replying("token-secret").then(q_users()))
}

pub fn token_delete(userid: &str, tokenid: &str) -> Call {
    Call::new(format!("Delete API token {}!{}", userid, tokenid), Method::Delete, format!("/access/users/{}/token/{}", enc(userid), enc(tokenid)), vec![]).then(q_users()).then(q_acl())
}

/// (`full-tokenid`, `value`) of a token creation answer.
pub fn token_secret(v: &Value) -> Option<(String, String)> {
    let id = st(v, "full-tokenid");
    let val = st(v, "value");
    (!id.is_empty() && !val.is_empty()).then_some((id, val))
}

pub fn parse_groups(v: &Value) -> Vec<(String, String, String)> {
    let mut g: Vec<(String, String, String)> = arr(v).iter().map(|e| (st(e, "groupid"), st(e, "users"), st(e, "comment"))).filter(|g| !g.0.is_empty()).collect();
    g.sort();
    g
}

pub fn group_create(id: &str, comment: &str) -> Result<Call, String> {
    if !ident(id) {
        return Err("group id: a letter, then letters, digits, - _ .".into());
    }
    let mut p = vec![("groupid", id.to_string())];
    if !comment.trim().is_empty() {
        p.push(("comment", comment.trim().to_string()));
    }
    Ok(Call::new(format!("New group {}", id), Method::Post, "/access/groups", p).then(q_groups()))
}

pub fn group_delete(id: &str) -> Call {
    Call::new(format!("Delete group {}", id), Method::Delete, format!("/access/groups/{}", enc(id)), vec![]).then(q_groups()).then(q_acl())
}

pub fn parse_roles(v: &Value) -> Vec<(String, bool, String)> {
    let mut r: Vec<(String, bool, String)> = arr(v).iter().map(|e| (st(e, "roleid"), flag(e, "special"), st(e, "privs"))).filter(|r| !r.0.is_empty()).collect();
    r.sort();
    r
}

pub fn parse_realms(v: &Value) -> Vec<(String, String)> {
    arr(v).iter().map(|e| (st(e, "realm"), st(e, "type"))).collect()
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Acl {
    pub path: String,
    /// user / group / token
    pub kind: String,
    pub who: String,
    pub role: String,
    pub propagate: bool,
}

pub fn parse_acl(v: &Value) -> Vec<Acl> {
    let mut out: Vec<Acl> = arr(v)
        .iter()
        .map(|e| Acl { path: st(e, "path"), kind: st(e, "type"), who: st(e, "ugid"), role: st(e, "roleid"), propagate: e.get("propagate").map(|_| flag(e, "propagate")).unwrap_or(true) })
        .collect();
    out.sort_by(|a, b| a.path.cmp(&b.path).then_with(|| a.who.cmp(&b.who)));
    out
}

fn acl_target(kind: &str) -> Result<&'static str, String> {
    match kind {
        "user" => Ok("users"),
        "group" => Ok("groups"),
        "token" => Ok("tokens"),
        _ => Err("grant to a user, group or token".into()),
    }
}

pub fn acl_set(a: &Acl, remove: bool) -> Result<Call, String> {
    if !a.path.starts_with('/') {
        return Err("the path starts with / (e.g. /, /vms/100, /storage/nfs, /pool/prod)".into());
    }
    if a.who.trim().is_empty() || a.role.trim().is_empty() {
        return Err("choose who and which role".into());
    }
    let mut p: Vec<(&str, String)> = vec![("path", a.path.clone()), ("roles", a.role.clone()), (acl_target(&a.kind)?, a.who.trim().to_string()), ("propagate", if a.propagate { "1" } else { "0" }.into())];
    if remove {
        p.push(("delete", "1".into()));
    }
    Ok(Call::new(format!("{} {} on {} for {}", if remove { "Revoke" } else { "Grant" }, a.role, a.path, a.who), Method::Put, "/access/acl", p).then(q_acl()))
}

// ---------------------------------------------------------------- HA groups / rules

pub fn q_ha_groups() -> Query {
    q("hagroups", "/cluster/ha/groups")
}
pub fn q_ha_rules() -> Query {
    q("harules", "/cluster/ha/rules")
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct HaGroup {
    pub id: String,
    /// "pve1:2,pve2:1"
    pub nodes: String,
    pub restricted: bool,
    pub nofailback: bool,
    pub comment: String,
}

pub fn parse_ha_groups(v: &Value) -> Vec<HaGroup> {
    let mut g: Vec<HaGroup> = arr(v)
        .iter()
        .map(|e| HaGroup { id: st(e, "group"), nodes: st(e, "nodes"), restricted: flag(e, "restricted"), nofailback: flag(e, "nofailback"), comment: st(e, "comment") })
        .filter(|g| !g.id.is_empty())
        .collect();
    g.sort_by(|a, b| a.id.cmp(&b.id));
    g
}

/// `node[:priority]` list, priorities 0..1000.
pub fn valid_ha_nodes(s: &str) -> bool {
    !s.trim().is_empty()
        && s.split(',').all(|p| {
            let (n, pr) = p.trim().split_once(':').unwrap_or((p.trim(), "0"));
            !n.is_empty() && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '.') && pr.parse::<u32>().map(|x| x <= 1000).unwrap_or(false)
        })
}

pub fn ha_group_save(g: &HaGroup, new: bool) -> Result<Call, String> {
    if !ident(&g.id) {
        return Err("group id: a letter, then letters, digits, - _ .".into());
    }
    if !valid_ha_nodes(&g.nodes) {
        return Err("nodes as node[:priority],... e.g. pve1:2,pve2:1".into());
    }
    let mut p: Vec<(&str, String)> = vec![
        ("nodes", g.nodes.split(',').map(str::trim).collect::<Vec<_>>().join(",")),
        ("restricted", if g.restricted { "1" } else { "0" }.into()),
        ("nofailback", if g.nofailback { "1" } else { "0" }.into()),
    ];
    if !g.comment.trim().is_empty() {
        p.push(("comment", g.comment.trim().to_string()));
    }
    Ok(if new {
        p.push(("group", g.id.clone()));
        Call::new(format!("New HA group {}", g.id), Method::Post, "/cluster/ha/groups", p)
    } else {
        Call::new(format!("HA group {}", g.id), Method::Put, format!("/cluster/ha/groups/{}", enc(&g.id)), p)
    }
    .then(q_ha_groups()))
}

pub fn ha_group_delete(id: &str) -> Call {
    Call::new(format!("Delete HA group {}", id), Method::Delete, format!("/cluster/ha/groups/{}", enc(id)), vec![]).then(q_ha_groups())
}

/// PVE 9 HA rule (`/cluster/ha/rules`): where resources may run (node affinity)
/// or whether they run together / apart (resource affinity).
#[derive(Debug, Clone, PartialEq)]
pub struct HaRule {
    pub id: String,
    /// "node-affinity" or "resource-affinity"
    pub kind: String,
    /// "vm:100,ct:101"
    pub resources: String,
    /// node affinity: "pve1:2,pve2:1"
    pub nodes: String,
    /// node affinity: run only on these nodes (otherwise only preferred)
    pub strict: bool,
    /// resource affinity: "positive" (together) or "negative" (apart)
    pub affinity: String,
    pub comment: String,
    pub disabled: bool,
}

impl Default for HaRule {
    fn default() -> Self {
        HaRule {
            id: String::new(),
            kind: "node-affinity".into(),
            resources: String::new(),
            nodes: String::new(),
            strict: false,
            affinity: "positive".into(),
            comment: String::new(),
            disabled: false,
        }
    }
}

pub fn parse_ha_rules(v: &Value) -> Vec<HaRule> {
    let mut r: Vec<HaRule> = arr(v)
        .iter()
        .map(|e| HaRule {
            id: st(e, "rule"),
            kind: st(e, "type"),
            resources: st(e, "resources"),
            nodes: st(e, "nodes"),
            strict: flag(e, "strict"),
            affinity: st(e, "affinity"),
            comment: st(e, "comment"),
            disabled: flag(e, "disable"),
        })
        .filter(|r| !r.id.is_empty())
        .collect();
    r.sort_by(|a, b| a.id.cmp(&b.id));
    r
}

/// HA resource id: `vm:<vmid>` or `ct:<vmid>`.
pub fn valid_ha_sid(s: &str) -> bool {
    s.split_once(':').map(|(k, id)| matches!(k, "vm" | "ct") && !id.is_empty() && id.chars().all(|c| c.is_ascii_digit())).unwrap_or(false)
}

fn clean_list(s: &str) -> String {
    s.split(',').map(str::trim).filter(|x| !x.is_empty()).collect::<Vec<_>>().join(",")
}

pub fn ha_rule_save(r: &HaRule, new: bool) -> Result<Call, String> {
    if !ident(&r.id) {
        return Err("rule id: a letter, then letters, digits, - _ .".into());
    }
    let resources = clean_list(&r.resources);
    if resources.is_empty() || !resources.split(',').all(valid_ha_sid) {
        return Err("resources as vm:100,ct:101".into());
    }
    let mut p: Vec<(&str, String)> = vec![("type", r.kind.clone()), ("resources", resources.clone()), ("disable", if r.disabled { "1" } else { "0" }.into())];
    match r.kind.as_str() {
        "node-affinity" => {
            if !valid_ha_nodes(&r.nodes) {
                return Err("nodes as node[:priority],... e.g. pve1:2,pve2:1".into());
            }
            p.push(("nodes", clean_list(&r.nodes)));
            p.push(("strict", if r.strict { "1" } else { "0" }.into()));
        }
        "resource-affinity" => {
            if resources.split(',').count() < 2 {
                return Err("a resource affinity rule needs at least two guests".into());
            }
            if !matches!(r.affinity.as_str(), "positive" | "negative") {
                return Err("affinity: positive (together) or negative (apart)".into());
            }
            p.push(("affinity", r.affinity.clone()));
        }
        _ => return Err("rule type: node-affinity or resource-affinity".into()),
    }
    if !r.comment.trim().is_empty() {
        p.push(("comment", r.comment.trim().to_string()));
    }
    Ok(if new {
        p.push(("rule", r.id.clone()));
        Call::new(format!("New HA rule {}", r.id), Method::Post, "/cluster/ha/rules", p)
    } else {
        Call::new(format!("HA rule {}", r.id), Method::Put, format!("/cluster/ha/rules/{}", enc(&r.id)), p)
    }
    .then(q_ha_rules()))
}

pub fn ha_rule_delete(id: &str) -> Call {
    Call::new(format!("Delete HA rule {}", id), Method::Delete, format!("/cluster/ha/rules/{}", enc(id)), vec![]).then(q_ha_rules())
}

/// What the HA manager should do with one guest.
#[derive(Debug, Clone, PartialEq)]
pub struct HaResourceSpec {
    /// started, stopped, ignored, disabled
    pub state: String,
    /// HA group (PVE 8; empty = any node)
    pub group: String,
    /// restarts on the same node before relocating (0..10)
    pub max_restart: u64,
    /// relocations to other nodes before giving up (0..10)
    pub max_relocate: u64,
    /// PVE 9: move back to the preferred node when it returns
    pub failback: bool,
    pub comment: String,
}

impl Default for HaResourceSpec {
    fn default() -> Self {
        HaResourceSpec { state: "started".into(), group: String::new(), max_restart: 1, max_relocate: 1, failback: true, comment: String::new() }
    }
}

pub const HA_STATES: [&str; 4] = ["started", "stopped", "ignored", "disabled"];

/// Add (`existing` false) or update a guest in HA. `pve9` selects the PVE 9
/// schema (failback, no groups); `before` is the current setting, so cleared
/// group / comment are deleted instead of left behind.
pub fn ha_resource_save(sid: &str, spec: &HaResourceSpec, before: Option<&HaResourceSpec>, pve9: bool) -> Result<Call, String> {
    if !valid_ha_sid(sid) {
        return Err(format!("not an HA resource id: {}", sid));
    }
    if !HA_STATES.contains(&spec.state.as_str()) {
        return Err(format!("unknown HA state {}", spec.state));
    }
    if spec.max_restart > 10 || spec.max_relocate > 10 {
        return Err("max restart / relocate: 0..10".into());
    }
    let mut p: Vec<(&str, String)> = vec![("state", spec.state.clone()), ("max_restart", spec.max_restart.to_string()), ("max_relocate", spec.max_relocate.to_string())];
    let mut delete = Vec::new();
    if !spec.group.is_empty() {
        if !ident(&spec.group) {
            return Err(format!("bad HA group name {}", spec.group));
        }
        p.push(("group", spec.group.clone()));
    } else if before.map(|b| !b.group.is_empty()).unwrap_or(false) {
        delete.push("group");
    }
    if !spec.comment.trim().is_empty() {
        p.push(("comment", spec.comment.trim().to_string()));
    } else if before.map(|b| !b.comment.is_empty()).unwrap_or(false) {
        delete.push("comment");
    }
    if pve9 {
        p.push(("failback", if spec.failback { "1" } else { "0" }.into()));
    }
    Ok(match before {
        None => {
            p.push(("sid", sid.to_string()));
            Call::new(format!("HA: add {} ({})", sid, spec.state), Method::Post, "/cluster/ha/resources", p)
        }
        Some(_) => {
            if !delete.is_empty() {
                p.push(("delete", delete.join(",")));
            }
            Call::new(format!("HA: {} -> {}", sid, spec.state), Method::Put, format!("/cluster/ha/resources/{}", enc(sid)), p)
        }
    })
}

pub fn ha_resource_remove(sid: &str) -> Call {
    Call::new(format!("HA: remove {}", sid), Method::Delete, format!("/cluster/ha/resources/{}", enc(sid)), vec![])
}

/// One line of `/cluster/ha/status/current` other than services:
/// quorum, the CRM master and the LRM of each node.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct HaStatusLine {
    /// "quorum", "master" or "lrm"
    pub kind: String,
    pub node: String,
    pub status: String,
}

pub fn parse_ha_status(v: &Value) -> Vec<HaStatusLine> {
    arr(v)
        .iter()
        .filter(|e| matches!(st(e, "type").as_str(), "quorum" | "master" | "lrm"))
        .map(|e| HaStatusLine { kind: st(e, "type"), node: st(e, "node"), status: st(e, "status") })
        .collect()
}

// ---------------------------------------------------------------- SDN

pub fn q_zones() -> Query {
    q("sdn:zones", "/cluster/sdn/zones")
}
pub fn q_vnets() -> Query {
    q("sdn:vnets", "/cluster/sdn/vnets")
}
pub fn q_subnets(vnet: &str) -> Query {
    Query { key: format!("sdn:subnets:{}", vnet), path: format!("/cluster/sdn/vnets/{}/subnets", enc(vnet)) }
}

/// (id, type or zone, detail, pending state)
pub fn parse_sdn(v: &Value, id: &str, kind: &str, detail: &[&str]) -> Vec<(String, String, String, String)> {
    let mut out: Vec<(String, String, String, String)> = arr(v)
        .iter()
        .map(|e| {
            let d = detail.iter().map(|k| st(e, k)).filter(|x| !x.is_empty()).collect::<Vec<_>>().join(" ");
            (st(e, id), st(e, kind), d, st(e, "state"))
        })
        .filter(|x| !x.0.is_empty())
        .collect();
    out.sort();
    out
}

/// SDN ids: letters and digits, at most 8 characters, starting with a letter.
pub fn valid_sdn_id(s: &str) -> bool {
    !s.is_empty() && s.len() <= 8 && s.chars().next().map(|c| c.is_ascii_alphabetic()).unwrap_or(false) && s.chars().all(|c| c.is_ascii_alphanumeric())
}

/// Zone of type simple or vlan (`bridge` for vlan).
pub fn zone_create(id: &str, kind: &str, bridge: &str) -> Result<Call, String> {
    if !valid_sdn_id(id) {
        return Err("zone id: up to 8 letters / digits, starting with a letter".into());
    }
    let mut p: Vec<(&str, String)> = vec![("zone", id.to_string()), ("type", kind.to_string()), ("ipam", "pve".into())];
    match kind {
        "simple" => {}
        "vlan" => {
            if bridge.is_empty() {
                return Err("a VLAN zone needs the bridge (e.g. vmbr0)".into());
            }
            p.push(("bridge", bridge.to_string()));
        }
        _ => return Err("zone type simple or vlan".into()),
    }
    Ok(Call::new(format!("SDN zone {} (pending)", id), Method::Post, "/cluster/sdn/zones", p).then(q_zones()))
}

pub fn vnet_create(id: &str, zone: &str, tag: Option<u32>, alias: &str) -> Result<Call, String> {
    if !valid_sdn_id(id) {
        return Err("VNet id: up to 8 letters / digits, starting with a letter".into());
    }
    if zone.is_empty() {
        return Err("choose the zone".into());
    }
    let mut p: Vec<(&str, String)> = vec![("vnet", id.to_string()), ("zone", zone.to_string())];
    if let Some(t) = tag {
        if !(1..4095).contains(&t) {
            return Err("VLAN tag 1-4094".into());
        }
        p.push(("tag", t.to_string()));
    }
    if !alias.trim().is_empty() {
        p.push(("alias", alias.trim().to_string()));
    }
    Ok(Call::new(format!("SDN VNet {} (pending)", id), Method::Post, "/cluster/sdn/vnets", p).then(q_vnets()))
}

pub fn subnet_create(vnet: &str, cidr: &str, gateway: &str, snat: bool) -> Result<Call, String> {
    if !super::node::valid_cidr(cidr.trim()) {
        return Err("subnet as CIDR, e.g. 10.10.0.0/24".into());
    }
    let mut p: Vec<(&str, String)> = vec![("subnet", cidr.trim().to_string()), ("type", "subnet".into())];
    if !gateway.trim().is_empty() {
        if gateway.trim().parse::<std::net::IpAddr>().is_err() {
            return Err("the gateway is an IP address".into());
        }
        p.push(("gateway", gateway.trim().to_string()));
    }
    if snat {
        p.push(("snat", "1".into()));
    }
    Ok(Call::new(format!("Subnet {} on {} (pending)", cidr.trim(), vnet), Method::Post, format!("/cluster/sdn/vnets/{}/subnets", enc(vnet)), p).then(q_subnets(vnet)))
}

/// Delete a zone, vnet or subnet (`what` = zones / vnets / subnets).
pub fn sdn_delete(what: &str, id: &str, vnet: &str) -> Result<Call, String> {
    let (path, rq) = match what {
        "zones" => (format!("/cluster/sdn/zones/{}", enc(id)), q_zones()),
        "vnets" => (format!("/cluster/sdn/vnets/{}", enc(id)), q_vnets()),
        // subnet ids look like "zone-10.10.0.0-24"
        "subnets" => (format!("/cluster/sdn/vnets/{}/subnets/{}", enc(vnet), enc(id)), q_subnets(vnet)),
        _ => return Err("unknown SDN object".into()),
    };
    Ok(Call::new(format!("Delete SDN {} {} (pending)", what.trim_end_matches('s'), id), Method::Delete, path, vec![]).then(rq))
}

pub fn sdn_apply() -> Call {
    Call::new("Apply SDN configuration", Method::Put, "/cluster/sdn", vec![]).timeout(900).then(q_zones()).then(q_vnets())
}

// ---------------------------------------------------------------- metric servers

pub fn q_metrics() -> Query {
    q("metrics", "/cluster/metrics/server")
}

/// (id, type, server:port, disabled)
pub fn parse_metrics(v: &Value) -> Vec<(String, String, String, bool)> {
    let mut m: Vec<(String, String, String, bool)> = arr(v).iter().map(|e| (st(e, "id"), st(e, "type"), format!("{}:{}", st(e, "server"), st(e, "port")), flag(e, "disable"))).filter(|m| !m.0.is_empty()).collect();
    m.sort();
    m
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct MetricServer {
    pub id: String,
    /// graphite / influxdb
    pub kind: String,
    pub server: String,
    pub port: u16,
    /// influxdb: udp / http / https
    pub proto: String,
    pub organization: String,
    pub bucket: String,
    pub token: String,
    /// graphite path prefix
    pub path: String,
}

pub fn metric_create(m: &MetricServer) -> Result<Call, String> {
    if !ident(&m.id) {
        return Err("id: a letter, then letters, digits, - _ .".into());
    }
    if m.server.trim().is_empty() || m.port == 0 {
        return Err("server and port are required".into());
    }
    let mut p: Vec<(&str, String)> = vec![("type", m.kind.clone()), ("server", m.server.trim().to_string()), ("port", m.port.to_string())];
    match m.kind.as_str() {
        "graphite" => {
            if !m.path.trim().is_empty() {
                p.push(("path", m.path.trim().to_string()));
            }
        }
        "influxdb" => {
            let proto = if m.proto.is_empty() { "udp" } else { m.proto.as_str() };
            p.push(("influxdbproto", proto.to_string()));
            if proto != "udp" {
                for (k, v) in [("organization", &m.organization), ("bucket", &m.bucket), ("token", &m.token)] {
                    if !v.trim().is_empty() {
                        p.push((k, v.trim().to_string()));
                    }
                }
            }
        }
        _ => return Err("type graphite or influxdb".into()),
    }
    Ok(Call::new(format!("Metric server {}", m.id), Method::Post, format!("/cluster/metrics/server/{}", enc(&m.id)), p).then(q_metrics()))
}

pub fn metric_delete(id: &str) -> Call {
    Call::new(format!("Delete metric server {}", id), Method::Delete, format!("/cluster/metrics/server/{}", enc(id)), vec![]).then(q_metrics())
}

// ---------------------------------------------------------------- notifications

pub fn q_targets() -> Query {
    q("notif:targets", "/cluster/notifications/targets")
}
pub fn q_matchers() -> Query {
    q("notif:matchers", "/cluster/notifications/matchers")
}

/// (name, type, comment, disabled, built-in)
pub fn parse_targets(v: &Value) -> Vec<(String, String, String, bool, bool)> {
    arr(v).iter().map(|e| (st(e, "name"), st(e, "type"), st(e, "comment"), flag(e, "disable"), st(e, "origin") == "builtin")).filter(|t| !t.0.is_empty()).collect()
}

/// (name, targets, severities, comment, disabled)
pub fn parse_matchers(v: &Value) -> Vec<(String, String, String, String, bool)> {
    let list = |e: &Value, k: &str| match e.get(k) {
        Some(Value::Array(a)) => a.iter().filter_map(|x| x.as_str()).collect::<Vec<_>>().join(", "),
        _ => st(e, k),
    };
    arr(v).iter().map(|e| (st(e, "name"), list(e, "target"), list(e, "match-severity"), st(e, "comment"), flag(e, "disable"))).filter(|m| !m.0.is_empty()).collect()
}

pub fn target_test(name: &str) -> Call {
    Call::new(format!("Test notification to {}", name), Method::Post, format!("/cluster/notifications/targets/{}/test", enc(name)), vec![])
}

pub fn endpoint_delete(kind: &str, name: &str, builtin: bool) -> Result<Call, String> {
    if builtin {
        return Err("built-in targets cannot be deleted".into());
    }
    if !matches!(kind, "sendmail" | "smtp" | "gotify" | "webhook") {
        return Err("unknown target type".into());
    }
    Ok(Call::new(format!("Delete notification target {}", name), Method::Delete, format!("/cluster/notifications/endpoints/{}/{}", kind, enc(name)), vec![]).then(q_targets()))
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Endpoint {
    /// gotify / smtp
    pub kind: String,
    pub name: String,
    pub server: String,
    pub token: String,
    pub port: u16,
    /// smtp: tls / starttls / insecure
    pub mode: String,
    pub from: String,
    pub mailto: String,
    pub username: String,
    pub password: String,
}

pub fn endpoint_create(e: &Endpoint) -> Result<Call, String> {
    if !ident(&e.name) {
        return Err("name: a letter, then letters, digits, - _ .".into());
    }
    let mut p: Vec<(&str, String)> = vec![("name", e.name.clone())];
    match e.kind.as_str() {
        "gotify" => {
            if !e.server.starts_with("http") || e.token.trim().is_empty() {
                return Err("Gotify needs the server URL (https://...) and an app token".into());
            }
            p.push(("server", e.server.trim().to_string()));
            p.push(("token", e.token.trim().to_string()));
        }
        "smtp" => {
            if e.server.trim().is_empty() || !e.from.contains('@') || !e.mailto.contains('@') {
                return Err("SMTP needs the server, the sender and at least one recipient".into());
            }
            p.push(("server", e.server.trim().to_string()));
            p.push(("from-address", e.from.trim().to_string()));
            for m in e.mailto.split([',', ';', ' ']).filter(|m| m.contains('@')) {
                p.push(("mailto", m.to_string()));
            }
            p.push(("mode", if e.mode.is_empty() { "tls".into() } else { e.mode.clone() }));
            if e.port > 0 {
                p.push(("port", e.port.to_string()));
            }
            if !e.username.trim().is_empty() {
                p.push(("username", e.username.trim().to_string()));
                p.push(("password", e.password.clone()));
            }
        }
        _ => return Err("type gotify or smtp".into()),
    }
    Ok(Call::new(format!("Notification target {}", e.name), Method::Post, format!("/cluster/notifications/endpoints/{}", e.kind), p).then(q_targets()))
}

// ---------------------------------------------------------------- resource mappings

pub fn q_mappings(kind: &str) -> Query {
    Query { key: format!("map:{}", kind), path: format!("/cluster/mapping/{}", kind) }
}

/// (id, description, node entries)
pub fn parse_mappings(v: &Value) -> Vec<(String, String, Vec<String>)> {
    let mut m: Vec<(String, String, Vec<String>)> = arr(v)
        .iter()
        .map(|e| (st(e, "id"), st(e, "description"), arr(e.get("map").unwrap_or(&Value::Null)).iter().filter_map(|x| x.as_str().map(String::from)).collect()))
        .filter(|m| !m.0.is_empty())
        .collect();
    m.sort();
    m
}

/// Map a host device of `node` under a cluster-wide name.
pub fn mapping_create(kind: &str, id: &str, node: &str, dev: &super::guest::HostDevice, description: &str) -> Result<Call, String> {
    if !ident(id) {
        return Err("mapping id: a letter, then letters, digits, - _ .".into());
    }
    let map = match kind {
        "pci" => format!("node={},path={},id={}", node, dev.id, dev.vendor_device),
        "usb" => format!("node={},id={}", node, dev.id),
        _ => return Err("pci or usb".into()),
    };
    let mut p: Vec<(&str, String)> = vec![("id", id.to_string()), ("map", map)];
    if !description.trim().is_empty() {
        p.push(("description", description.trim().to_string()));
    }
    Ok(Call::new(format!("Resource mapping {}", id), Method::Post, format!("/cluster/mapping/{}", kind), p).then(q_mappings(kind)))
}

pub fn mapping_delete(kind: &str, id: &str) -> Call {
    Call::new(format!("Delete mapping {}", id), Method::Delete, format!("/cluster/mapping/{}/{}", kind, enc(id)), vec![]).then(q_mappings(kind))
}

// ---------------------------------------------------------------- log, options

pub fn q_cluster_log() -> Query {
    q("clog", "/cluster/log?max=500")
}

/// (time, node, user, tag, message, priority)
pub fn parse_cluster_log(v: &Value) -> Vec<(u64, String, String, String, String, u64)> {
    let mut l: Vec<(u64, String, String, String, String, u64)> = arr(v).iter().map(|e| (num(e, "time"), st(e, "node"), st(e, "user"), st(e, "tag"), st(e, "msg"), num(e, "pri"))).collect();
    l.sort_by_key(|x| std::cmp::Reverse(x.0));
    l
}

pub fn q_options() -> Query {
    q("dcopts", "/cluster/options")
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct DcOptions {
    pub keyboard: String,
    pub email_from: String,
    pub mac_prefix: String,
    pub max_workers: String,
    /// secure / insecure
    pub migration_type: String,
    pub migration_network: String,
    /// "" / applet / vv / html5 / xtermjs
    pub console: String,
    /// conditional / freeze / failover / migrate
    pub ha_shutdown: String,
}

fn opt_part(s: &str, key: &str) -> String {
    s.split(',').find_map(|p| p.strip_prefix(&format!("{}=", key))).unwrap_or("").to_string()
}

pub fn parse_options(v: &Value) -> DcOptions {
    let mig = st(v, "migration");
    DcOptions {
        keyboard: st(v, "keyboard"),
        email_from: st(v, "email_from"),
        mac_prefix: st(v, "mac_prefix"),
        max_workers: st(v, "max_workers"),
        migration_type: opt_part(&mig, "type"),
        migration_network: opt_part(&mig, "network"),
        console: st(v, "console"),
        ha_shutdown: opt_part(&st(v, "ha"), "shutdown_policy"),
    }
}

pub fn set_options(o: &DcOptions) -> Result<Call, String> {
    let mut p: Vec<(&str, String)> = Vec::new();
    let mut del = Vec::new();
    if !o.mac_prefix.is_empty() && !o.mac_prefix.split(':').all(|x| x.len() == 2 && x.chars().all(|c| c.is_ascii_hexdigit())) {
        return Err("MAC prefix like BC:24:11".into());
    }
    if !o.max_workers.is_empty() && o.max_workers.parse::<u32>().map(|n| n == 0).unwrap_or(true) {
        return Err("max workers is a positive number".into());
    }
    if !o.migration_network.is_empty() && !super::node::valid_cidr(&o.migration_network) {
        return Err("migration network as CIDR, e.g. 10.10.10.0/24".into());
    }
    if !o.email_from.is_empty() && !o.email_from.contains('@') {
        return Err("email from is an address".into());
    }
    for (k, v) in [("keyboard", &o.keyboard), ("email_from", &o.email_from), ("mac_prefix", &o.mac_prefix), ("max_workers", &o.max_workers), ("console", &o.console)] {
        if v.is_empty() {
            del.push(k);
        } else {
            p.push((k, v.clone()));
        }
    }
    if o.migration_type.is_empty() && o.migration_network.is_empty() {
        del.push("migration");
    } else {
        let mut m = format!("type={}", if o.migration_type.is_empty() { "secure" } else { o.migration_type.as_str() });
        if !o.migration_network.is_empty() {
            m.push_str(&format!(",network={}", o.migration_network));
        }
        p.push(("migration", m));
    }
    if o.ha_shutdown.is_empty() {
        del.push("ha");
    } else {
        p.push(("ha", format!("shutdown_policy={}", o.ha_shutdown)));
    }
    if !del.is_empty() {
        p.push(("delete", del.join(",")));
    }
    Ok(Call::new("Datacenter options", Method::Put, "/cluster/options", p).then(q_options()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn access() {
        let u = parse_users(&json!([{"userid": "root@pam", "enable": 1, "tokens": [{"tokenid": "mon", "privsep": 0}]}, {"userid": "a@pve", "enable": 0, "groups": ["ops", "dev"]}]));
        assert_eq!((u[0].id.as_str(), u[0].enabled, u[0].groups.as_str()), ("a@pve", false, "ops,dev"));
        assert!(!u[1].tokens[0].privsep);
        assert!(create_user("mario", "", "", "", "").is_err());
        assert!(create_user("mario@pam", "password1", "", "", "").is_err());
        assert!(create_user("mario@pve", "short", "", "", "").is_err());
        let c = create_user("mario@pve", "password1", "m@x.it", "", "").unwrap();
        assert_eq!((c.param("password"), c.param("groups")), (Some("password1"), None));
        assert!(user_delete("root@pam", "x").is_err() && user_delete("a@pve", "a@pve").is_err());
        assert_eq!(user_delete("a@pve", "root@pam").unwrap().path, "/access/users/a%40pve");
        let t = token_create("a@pve", "backup", true, "").unwrap();
        assert_eq!((t.path.as_str(), t.reply.as_deref()), ("/access/users/a%40pve/token/backup", Some("token-secret")));
        assert!(token_create("a@pve", "bad id", true, "").is_err());
        assert_eq!(token_secret(&json!({"full-tokenid": "a@pve!backup", "value": "uuid"})), Some(("a@pve!backup".into(), "uuid".into())));
        let a = Acl { path: "/vms/100".into(), kind: "group".into(), who: "ops".into(), role: "PVEVMUser".into(), propagate: true };
        let c = acl_set(&a, true).unwrap();
        assert_eq!((c.param("groups"), c.param("delete")), (Some("ops"), Some("1")));
        assert!(acl_set(&Acl { path: "vms".into(), ..a.clone() }, false).is_err());
        assert_eq!(parse_acl(&json!([{"path": "/", "type": "user", "ugid": "a@pve", "roleid": "Administrator", "propagate": 0}]))[0].propagate, false);
        assert_eq!(group_create("ops", "").unwrap().param("groupid"), Some("ops"));
        assert_eq!(parse_roles(&json!([{"roleid": "PVEAdmin", "special": 1, "privs": "VM.Audit"}]))[0].1, true);
    }

    #[test]
    fn ha() {
        assert!(valid_ha_nodes("pve1:2, pve2") && !valid_ha_nodes("pve1:x") && !valid_ha_nodes(""));
        let g = HaGroup { id: "prefer1".into(), nodes: "pve1:2, pve2:1".into(), restricted: true, ..Default::default() };
        let c = ha_group_save(&g, true).unwrap();
        assert_eq!((c.method, c.param("nodes"), c.param("group")), (Method::Post, Some("pve1:2,pve2:1"), Some("prefer1")));
        assert_eq!(ha_group_save(&g, false).unwrap().path, "/cluster/ha/groups/prefer1");
        assert_eq!(parse_ha_groups(&json!([{"group": "g", "nodes": "a", "restricted": 1}]))[0].restricted, true);
        assert_eq!(parse_ha_rules(&json!([{"rule": "r1", "type": "node-affinity", "resources": "vm:100"}]))[0].kind, "node-affinity");
    }

    #[test]
    fn ha_rules_and_resources() {
        assert!(valid_ha_sid("vm:100") && valid_ha_sid("ct:5") && !valid_ha_sid("vm:") && !valid_ha_sid("qemu:100"));
        let r = HaRule { id: "web-on-pve1".into(), resources: "vm:100, ct:101".into(), nodes: "pve1:2,pve2".into(), strict: true, ..Default::default() };
        let c = ha_rule_save(&r, true).unwrap();
        assert_eq!((c.method, c.param("resources"), c.param("strict"), c.param("rule")), (Method::Post, Some("vm:100,ct:101"), Some("1"), Some("web-on-pve1")));
        assert_eq!(c.param("affinity"), None);
        let up = ha_rule_save(&r, false).unwrap();
        assert_eq!((up.path.as_str(), up.param("type")), ("/cluster/ha/rules/web-on-pve1", Some("node-affinity")));
        let apart = HaRule { id: "dc-apart".into(), kind: "resource-affinity".into(), resources: "vm:100".into(), affinity: "negative".into(), ..Default::default() };
        assert!(ha_rule_save(&apart, true).is_err(), "needs two guests");
        let apart = HaRule { resources: "vm:100,vm:101".into(), ..apart };
        let c = ha_rule_save(&apart, true).unwrap();
        assert_eq!((c.param("affinity"), c.param("nodes")), (Some("negative"), None));

        let spec = HaResourceSpec { max_restart: 2, ..Default::default() };
        let add = ha_resource_save("vm:100", &spec, None, false).unwrap();
        assert_eq!((add.method, add.param("sid"), add.param("max_restart"), add.param("failback")), (Method::Post, Some("vm:100"), Some("2"), None));
        let before = HaResourceSpec { group: "g1".into(), comment: "x".into(), ..Default::default() };
        let up = ha_resource_save("vm:100", &spec, Some(&before), true).unwrap();
        assert_eq!((up.method, up.param("delete"), up.param("failback")), (Method::Put, Some("group,comment"), Some("1")));
        assert!(ha_resource_save("vm:100", &HaResourceSpec { state: "on".into(), ..Default::default() }, None, false).is_err());
        assert_eq!(ha_resource_remove("ct:200").path, "/cluster/ha/resources/ct%3A200");

        let s = parse_ha_status(&json!([
            {"type": "quorum", "status": "OK"},
            {"type": "master", "node": "pve1", "status": "active"},
            {"type": "lrm", "node": "pve2", "status": "idle"},
            {"type": "service", "sid": "vm:100", "state": "started"}
        ]));
        assert_eq!(s.len(), 3);
        assert_eq!((s[2].node.as_str(), s[2].status.as_str()), ("pve2", "idle"));
    }

    #[test]
    fn sdn() {
        assert!(valid_sdn_id("vnet1") && !valid_sdn_id("toolongid") && !valid_sdn_id("1a"));
        assert!(zone_create("z1", "vlan", "").is_err());
        assert_eq!(zone_create("z1", "vlan", "vmbr0").unwrap().param("bridge"), Some("vmbr0"));
        assert!(vnet_create("v1", "z1", Some(5000), "").is_err());
        assert_eq!(vnet_create("v1", "z1", Some(20), "lab").unwrap().param("tag"), Some("20"));
        assert!(subnet_create("v1", "10.0.0.0", "", false).is_err());
        assert_eq!(subnet_create("v1", "10.0.0.0/24", "10.0.0.1", true).unwrap().param("snat"), Some("1"));
        assert_eq!(sdn_delete("subnets", "z1-10.0.0.0-24", "v1").unwrap().path, "/cluster/sdn/vnets/v1/subnets/z1-10.0.0.0-24");
        assert_eq!(parse_sdn(&json!([{"vnet": "v1", "zone": "z1", "tag": 20, "state": "new"}]), "vnet", "zone", &["tag", "alias"])[0], ("v1".into(), "z1".into(), "20".into(), "new".into()));
        assert_eq!(sdn_apply().method, Method::Put);
    }

    #[test]
    fn metrics_notifications() {
        let m = MetricServer { id: "influx".into(), kind: "influxdb".into(), server: "10.0.0.5".into(), port: 8086, proto: "https".into(), bucket: "pve".into(), organization: "o".into(), token: "t".into(), ..Default::default() };
        let c = metric_create(&m).unwrap();
        assert_eq!((c.param("influxdbproto"), c.param("bucket")), (Some("https"), Some("pve")));
        assert_eq!(metric_create(&MetricServer { proto: "udp".into(), ..m.clone() }).unwrap().param("bucket"), None);
        assert!(metric_create(&MetricServer { port: 0, ..m }).is_err());
        assert!(endpoint_delete("sendmail", "mail-to-root", true).is_err());
        assert_eq!(endpoint_delete("gotify", "g", false).unwrap().path, "/cluster/notifications/endpoints/gotify/g");
        let e = Endpoint { kind: "smtp".into(), name: "mail".into(), server: "smtp.x.it".into(), from: "pve@x.it".into(), mailto: "a@x.it, b@x.it".into(), ..Default::default() };
        let c = endpoint_create(&e).unwrap();
        assert_eq!(c.params.iter().filter(|(k, _)| k == "mailto").count(), 2);
        assert!(endpoint_create(&Endpoint { kind: "gotify".into(), server: "x".into(), ..e }).is_err());
        assert_eq!(parse_matchers(&json!([{"name": "default", "target": ["mail-to-root"], "match-severity": ["error"]}]))[0].1, "mail-to-root");
        assert_eq!(parse_targets(&json!([{"name": "mail-to-root", "type": "sendmail", "origin": "builtin"}]))[0].4, true);
    }

    #[test]
    fn mappings_options() {
        let dev = super::super::guest::HostDevice { id: "0000:01:00.0".into(), vendor_device: "10de:1b80".into(), ..Default::default() };
        assert_eq!(mapping_create("pci", "gpu", "pve1", &dev, "").unwrap().param("map"), Some("node=pve1,path=0000:01:00.0,id=10de:1b80"));
        assert_eq!(parse_mappings(&json!([{"id": "gpu", "map": ["node=pve1,path=x"]}]))[0].2.len(), 1);
        let o = parse_options(&json!({"keyboard": "it", "migration": "type=insecure,network=10.0.0.0/24", "ha": "shutdown_policy=migrate"}));
        assert_eq!((o.migration_type.as_str(), o.migration_network.as_str(), o.ha_shutdown.as_str()), ("insecure", "10.0.0.0/24", "migrate"));
        let c = set_options(&o).unwrap();
        assert_eq!(c.param("migration"), Some("type=insecure,network=10.0.0.0/24"));
        assert_eq!(c.param("delete"), Some("email_from,mac_prefix,max_workers,console"));
        assert!(set_options(&DcOptions { mac_prefix: "zz".into(), ..o.clone() }).is_err());
        assert!(set_options(&DcOptions { max_workers: "0".into(), ..o }).is_err());
        assert_eq!(parse_cluster_log(&json!([{"time": 1, "msg": "a"}, {"time": 2, "msg": "b"}]))[0].4, "b");
    }
}
