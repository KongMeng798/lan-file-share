//! Signed device-group events and the membership rules derived from them.
//!
//! Event payloads are signed as their exact UTF-8 JSON bytes. Membership is a
//! function of the validated event DAG, never of arrival order.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::Path;

use anyhow::{Context, Result, anyhow, bail};
use p256::PublicKey;
use p256::ecdsa::DerSignature;
use p256::ecdsa::signature::Verifier;
use p256::pkcs8::DecodePublicKey;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

use super::identity::{Identity, id_from_spki, validate_spki_b64};
use super::util::{
    b64_decode, b64_encode, hex_lower, is_lower_hex_64, random_bytes, read_json_file,
    write_json_file,
};

const GROUP_FILE: &str = "group.json";
const MAX_EVENTS: usize = 4096;
const MAX_PAYLOAD_BYTES: usize = 64 * 1024;
/// The signed event log must fit inside one LAN/1 frame together with the
/// file list and JSON wrapper. Keeping the persisted envelope bytes bounded is
/// what makes `sync` and `pair` fit the 1 MiB frame limit for any history.
const MAX_STORED_BYTES: usize = 384 * 1024;
const MAX_SIGNATURE_BYTES: usize = 512;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Envelope {
    pub p: String,
    pub s: String,
}

impl Envelope {
    pub fn to_value(&self) -> Value {
        serde_json::json!({"p": self.p, "s": self.s})
    }

    pub fn from_value(value: &Value) -> Option<Self> {
        let object = value.as_object()?;
        let p = object.get("p")?.as_str()?.to_string();
        let s = object.get("s")?.as_str()?.to_string();
        if p.len() > MAX_PAYLOAD_BYTES * 2 || s.len() > MAX_SIGNATURE_BYTES * 2 {
            return None;
        }
        Some(Self { p, s })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct EventPayload {
    op: String,
    by: String,
    who: String,
    parents: Vec<String>,
    nonce: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Op {
    Root,
    Add,
    Remove,
}

#[derive(Debug, Clone)]
pub struct Event {
    pub id: String,
    pub envelope: Envelope,
    payload: EventPayload,
    payload_bytes: Vec<u8>,
    op: Op,
    signer_id: String,
    target_id: String,
}

impl Event {
    fn parents(&self) -> &[String] {
        &self.payload.parents
    }
}

#[derive(Debug, Clone, Default)]
#[allow(dead_code)]
pub struct MergeReport {
    pub accepted: usize,
    pub rejected: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct StoredGroup {
    version: u32,
    root: String,
    events: Vec<Envelope>,
    #[serde(default)]
    retired_roots: BTreeSet<String>,
}

/// Valid events only. Invalid or orphaned events are never persisted.
#[derive(Debug, Clone)]
pub struct GroupStore {
    root_id: String,
    events: BTreeMap<String, Event>,
    retired_roots: BTreeSet<String>,
}

impl GroupStore {
    pub fn create(identity: &Identity) -> Result<Self> {
        let root = create_signed_event(identity, Op::Root, &identity.spki_b64(), Vec::new())?;
        let root_id = root.id.clone();
        let mut events = BTreeMap::new();
        events.insert(root_id.clone(), root);
        let order = topological_order(&events)?;
        let valid = local_valid(&events, &order, &root_id);
        if !valid.contains(&root_id) {
            bail!("无法验证新设备组根事件");
        }
        if stored_size(&events) > MAX_STORED_BYTES {
            bail!("设备组事件日志超过大小上限");
        }
        Ok(Self {
            root_id,
            events: filter_events(events, &valid),
            retired_roots: BTreeSet::new(),
        })
    }

    pub fn load(data_dir: &Path) -> Result<Option<Self>> {
        let path = data_dir.join(GROUP_FILE);
        let Some(stored) = read_json_file::<StoredGroup>(&path)? else {
            return Ok(None);
        };
        if stored.version != 1 {
            bail!("设备组文件版本不受支持");
        }
        let mut store = Self::from_envelopes(stored.events, true)?;
        if store.root_id != stored.root {
            bail!("设备组文件根事件不一致");
        }
        if stored.retired_roots.contains(&store.root_id)
            || stored.retired_roots.iter().any(|id| !is_lower_hex_64(id))
        {
            bail!("旧设备组标识无效");
        }
        store.retired_roots = stored.retired_roots;
        Ok(Some(store))
    }

    pub fn save(&self, data_dir: &Path) -> Result<()> {
        let stored = StoredGroup {
            version: 1,
            root: self.root_id.clone(),
            events: self.envelopes(),
            retired_roots: self.retired_roots.clone(),
        };
        write_json_file(&data_dir.join(GROUP_FILE), &stored)
    }

    pub fn from_envelopes(envelopes: Vec<Envelope>, require_all: bool) -> Result<Self> {
        let mut parsed = Vec::new();
        for envelope in envelopes {
            parsed.push(parse_event(&envelope).context("设备组事件无效")?);
        }
        let roots: BTreeSet<String> = parsed
            .iter()
            .filter(|event| event.op == Op::Root)
            .map(|event| event.id.clone())
            .collect();
        if roots.len() != 1 {
            bail!("设备组必须恰好有一个根事件");
        }
        let root_id = roots.into_iter().next().unwrap_or_default();
        let mut events = BTreeMap::new();
        for event in parsed {
            if let Some(existing) = events.insert(event.id.clone(), event.clone()) {
                if existing.payload_bytes != event.payload_bytes {
                    bail!("事件 ID 冲突");
                }
            }
        }
        if events.len() > MAX_EVENTS {
            bail!("设备组事件过多");
        }
        if stored_size(&events) > MAX_STORED_BYTES {
            bail!("设备组事件日志超过大小上限");
        }
        let order = topological_order(&events)?;
        let valid = local_valid(&events, &order, &root_id);
        if require_all {
            let invalid: Vec<&String> = events.keys().filter(|id| !valid.contains(*id)).collect();
            if !invalid.is_empty() {
                bail!("设备组包含未通过验证的事件");
            }
        }
        Ok(Self {
            root_id,
            events: filter_events(events, &valid),
            retired_roots: BTreeSet::new(),
        })
    }

    pub fn merge(&mut self, offered: &[Envelope]) -> Result<MergeReport> {
        let mut parse_failures = 0usize;
        let mut new_ids = Vec::new();
        let mut candidate = self.events.clone();
        for envelope in offered {
            let event = match parse_event(envelope) {
                Ok(event) => event,
                Err(_) => {
                    parse_failures += 1;
                    continue;
                }
            };
            if event.op == Op::Root && event.id != self.root_id {
                bail!("拒绝不同根事件的设备组");
            }
            if let Some(existing) = candidate.get(&event.id) {
                if existing.payload_bytes != event.payload_bytes {
                    bail!("事件 ID 冲突");
                }
                continue;
            }
            let id = event.id.clone();
            candidate.insert(id.clone(), event);
            new_ids.push(id);
        }
        if candidate.len() > MAX_EVENTS {
            bail!("设备组事件过多");
        }
        if stored_size(&candidate) > MAX_STORED_BYTES {
            bail!("设备组事件日志超过大小上限");
        }
        let order = topological_order(&candidate)?;
        let local = local_valid(&candidate, &order, &self.root_id);
        let merged = filter_events(candidate, &local);
        let accepted = new_ids.iter().filter(|id| merged.contains_key(*id)).count();
        self.events = merged;
        Ok(MergeReport {
            accepted,
            rejected: parse_failures + new_ids.len().saturating_sub(accepted),
        })
    }

    pub fn root_id(&self) -> &str {
        &self.root_id
    }

    pub fn can_switch_from(&self, id: &str) -> bool {
        let members = self.members();
        !members.contains(id) || members.len() == 1
    }

    pub fn needs_switch_confirmation(&self, id: &str) -> bool {
        self.event_count() > 1 && self.can_switch_from(id)
    }

    pub fn includes_legacy_shares(&self) -> bool {
        self.retired_roots.is_empty()
    }

    pub fn join_offer(&self, mut offered: Self) -> Result<Self> {
        if self.retired_roots.contains(offered.root_id()) {
            bail!("无法加入这个旧设备组，请使用另一个设备组的配对码");
        }
        if self.root_id == offered.root_id {
            let mut merged = self.clone();
            merged.merge(&offered.envelopes())?;
            return Ok(merged);
        }
        offered.retired_roots.clone_from(&self.retired_roots);
        offered.retired_roots.insert(self.root_id.clone());
        Ok(offered)
    }

    pub fn event_count(&self) -> usize {
        self.events.len()
    }

    pub fn envelopes(&self) -> Vec<Envelope> {
        let order = topological_order(&self.events).unwrap_or_default();
        order
            .into_iter()
            .filter_map(|id| self.events.get(&id).map(|event| event.envelope.clone()))
            .collect()
    }

    pub fn members(&self) -> BTreeSet<String> {
        self.visibility().members
    }

    pub fn is_member(&self, id: &str) -> bool {
        self.members().contains(id)
    }

    pub fn revoked_ids(&self) -> BTreeSet<String> {
        self.visibility().revoked
    }

    fn visibility(&self) -> Visibility {
        compute_visibility(&self.events, &self.root_id)
    }

    pub fn add_member(&mut self, identity: &Identity, new_spki_b64: &str) -> Result<Envelope> {
        let (new_id, _) = validate_spki_b64(new_spki_b64)?;
        if !self.is_member(identity.id()) {
            bail!("本机不在设备组内，不能邀请设备");
        }
        if self.revoked_ids().contains(&new_id) {
            bail!("该身份已被撤销，需使用新身份");
        }
        let parents = self.heads();
        let event = create_signed_event(identity, Op::Add, new_spki_b64, parents)?;
        let envelope = event.envelope.clone();
        let previous = self.events.clone();
        self.insert_validated(event)?;
        if !self.is_member(&new_id) {
            self.events = previous;
            bail!("邀请事件未能授予成员身份");
        }
        Ok(envelope)
    }

    pub fn remove_member(&mut self, identity: &Identity, target_id: &str) -> Result<Envelope> {
        if !is_lower_hex_64(target_id) {
            bail!("目标设备 ID 无效");
        }
        if target_id == identity.id() {
            bail!("不能移除自己");
        }
        if !self.is_member(identity.id()) {
            bail!("本机不在设备组内");
        }
        if !self.is_member(target_id) {
            bail!("目标设备不在设备组内");
        }
        let parents = self.heads();
        let event = create_signed_event(identity, Op::Remove, target_id, parents)?;
        let envelope = event.envelope.clone();
        let previous = self.events.clone();
        self.insert_validated(event)?;
        if !self.revoked_ids().contains(target_id) {
            self.events = previous;
            bail!("移除事件未能撤销目标");
        }
        Ok(envelope)
    }

    fn insert_validated(&mut self, event: Event) -> Result<()> {
        let mut candidate = self.events.clone();
        if candidate.contains_key(&event.id) {
            return Ok(());
        }
        let id = event.id.clone();
        candidate.insert(id.clone(), event);
        if stored_size(&candidate) > MAX_STORED_BYTES {
            bail!("设备组事件日志超过大小上限");
        }
        let order = topological_order(&candidate)?;
        let valid = local_valid(&candidate, &order, &self.root_id);
        if !valid.contains(&id) {
            bail!("新事件未通过设备组验证");
        }
        self.events = filter_events(candidate, &valid);
        Ok(())
    }

    /// Leaf events of the validated DAG, sorted. New events reference this set
    /// instead of the entire history so frames stay small.
    pub fn heads(&self) -> Vec<String> {
        let mut referenced = BTreeSet::new();
        for event in self.events.values() {
            for parent in event.parents() {
                referenced.insert(parent.clone());
            }
        }
        self.events
            .keys()
            .filter(|id| !referenced.contains(*id))
            .cloned()
            .collect()
    }
}

fn create_signed_event(
    identity: &Identity,
    op: Op,
    who: &str,
    parents: Vec<String>,
) -> Result<Event> {
    let payload = EventPayload {
        op: match op {
            Op::Root => "root",
            Op::Add => "add",
            Op::Remove => "remove",
        }
        .to_string(),
        by: identity.spki_b64(),
        who: who.to_string(),
        parents,
        nonce: b64_encode(&random_bytes(16)?),
    };
    let payload_bytes = serde_json::to_vec(&payload)?;
    let signature = identity.sign(&payload_bytes)?;
    let envelope = Envelope {
        p: b64_encode(&payload_bytes),
        s: b64_encode(&signature),
    };
    parse_event(&envelope)
}

fn parse_event(envelope: &Envelope) -> Result<Event> {
    let payload_bytes = b64_decode(&envelope.p)?;
    if payload_bytes.is_empty() || payload_bytes.len() > MAX_PAYLOAD_BYTES {
        bail!("事件 payload 长度无效");
    }
    let payload: EventPayload =
        serde_json::from_slice(&payload_bytes).context("事件 payload 不是有效 JSON")?;
    let op = match payload.op.as_str() {
        "root" => Op::Root,
        "add" => Op::Add,
        "remove" => Op::Remove,
        _ => bail!("未知事件类型"),
    };
    if payload.parents.len() > MAX_EVENTS {
        bail!("父事件过多");
    }
    let mut seen = BTreeSet::new();
    for parent in &payload.parents {
        if !is_lower_hex_64(parent) {
            bail!("父事件 ID 无效");
        }
        if !seen.insert(parent.clone()) {
            bail!("父事件重复");
        }
    }
    let sorted: Vec<String> = seen.into_iter().collect();
    if sorted != payload.parents {
        bail!("父事件必须排序且不重复");
    }
    match op {
        Op::Root => {
            if !payload.parents.is_empty() {
                bail!("根事件不能有父事件");
            }
            if payload.who != payload.by {
                bail!("根事件的 who 必须等于 by");
            }
        }
        Op::Add | Op::Remove => {
            if payload.parents.is_empty() {
                bail!("非根事件必须引用父事件");
            }
        }
    }
    let nonce = b64_decode(&payload.nonce)?;
    if nonce.len() != 16 {
        bail!("nonce 必须是 16 字节");
    }
    let signer_spki = b64_decode(&payload.by)?;
    let signer_id = id_from_spki(&signer_spki)?;
    let public_key =
        PublicKey::from_public_key_der(&signer_spki).map_err(|_| anyhow!("签名人公钥无效"))?;
    let signature = b64_decode(&envelope.s)?;
    if signature.is_empty() || signature.len() > MAX_SIGNATURE_BYTES {
        bail!("签名长度无效");
    }
    let signature =
        DerSignature::from_bytes(&signature).map_err(|_| anyhow!("事件签名不是 DER ECDSA"))?;
    let verifying_key = p256::ecdsa::VerifyingKey::from(&public_key);
    verifying_key
        .verify(&payload_bytes, &signature)
        .map_err(|_| anyhow!("事件签名验证失败"))?;
    let target_id = match op {
        Op::Root => signer_id.clone(),
        Op::Add => validate_spki_b64(&payload.who)?.0,
        Op::Remove => {
            if !is_lower_hex_64(&payload.who) {
                bail!("移除目标不是设备 ID");
            }
            if payload.who == signer_id {
                bail!("不能移除自己");
            }
            payload.who.clone()
        }
    };
    let id = hex_lower(&Sha256::digest(&payload_bytes));
    Ok(Event {
        id,
        envelope: envelope.clone(),
        payload,
        payload_bytes,
        op,
        signer_id,
        target_id,
    })
}

fn stored_size(events: &BTreeMap<String, Event>) -> usize {
    events
        .values()
        .map(|event| {
            event.envelope.p.len() + event.envelope.s.len() + event.payload.parents.len() * 64 + 256
        })
        .sum()
}

fn filter_events(
    events: BTreeMap<String, Event>,
    valid: &HashSet<String>,
) -> BTreeMap<String, Event> {
    events
        .into_iter()
        .filter(|(id, _)| valid.contains(id))
        .collect()
}

fn topological_order(events: &BTreeMap<String, Event>) -> Result<Vec<String>> {
    let mut eligible = HashSet::new();
    let mut visiting = HashSet::new();
    for id in events.keys() {
        eligibility(id, events, &mut eligible, &mut visiting)?;
    }
    let mut children: HashMap<&str, Vec<&str>> = HashMap::new();
    let mut indegree: HashMap<&str, usize> = HashMap::new();
    for id in &eligible {
        indegree.insert(id.as_str(), 0);
    }
    for id in &eligible {
        let event = &events[id];
        for parent in event.parents() {
            if eligible.contains(parent) {
                children
                    .entry(parent.as_str())
                    .or_default()
                    .push(id.as_str());
                *indegree.entry(id.as_str()).or_default() += 1;
            }
        }
    }
    let mut ready: BTreeSet<&str> = indegree
        .iter()
        .filter(|(_, degree)| **degree == 0)
        .map(|(id, _)| *id)
        .collect();
    let mut order = Vec::with_capacity(eligible.len());
    while let Some(id) = ready.pop_first() {
        order.push(id.to_string());
        if let Some(next) = children.get(id) {
            for child in next {
                if let Some(degree) = indegree.get_mut(child) {
                    *degree = degree.saturating_sub(1);
                    if *degree == 0 {
                        ready.insert(child);
                    }
                }
            }
        }
    }
    if order.len() != eligible.len() {
        bail!("设备组事件引用成环");
    }
    Ok(order)
}

fn eligibility<'a>(
    id: &'a str,
    events: &'a BTreeMap<String, Event>,
    eligible: &mut HashSet<String>,
    visiting: &mut HashSet<String>,
) -> Result<bool> {
    if eligible.contains(id) {
        return Ok(true);
    }
    if !visiting.insert(id.to_string()) {
        bail!("设备组事件引用成环");
    }
    let Some(event) = events.get(id) else {
        visiting.remove(id);
        return Ok(false);
    };
    let mut all = true;
    for parent in event.parents() {
        if !eligibility(parent, events, eligible, visiting)? {
            all = false;
        }
    }
    visiting.remove(id);
    if all {
        eligible.insert(id.to_string());
    }
    Ok(all)
}

/// Causal validity: the signer must be a member at the event's own parent
/// cut. This is what makes an event part of the persisted history. It does not
/// apply the merged, global exclusion of concurrent adds, so events remain
/// available for later closure even when they no longer grant power.
fn local_valid(
    events: &BTreeMap<String, Event>,
    order: &[String],
    root_id: &str,
) -> HashSet<String> {
    let Some(root) = events.get(root_id) else {
        return HashSet::new();
    };
    let root_signer = root.signer_id.clone();
    let ancestors = ancestor_map(events, order);
    let mut valid: HashSet<String> = order.iter().cloned().collect();
    let mut history: Vec<HashSet<String>> = Vec::new();
    for _ in 0..128 {
        let mut next: HashSet<String> = HashSet::new();
        next.insert(root_id.to_string());
        for id in order {
            if id == root_id {
                continue;
            }
            let event = &events[id];
            if !event.parents().iter().all(|parent| next.contains(parent)) {
                continue;
            }
            let members = members_at(event.parents(), &next, events, &ancestors, &root_signer);
            if members.contains(&event.signer_id) {
                next.insert(id.clone());
            }
        }
        if next == valid {
            return valid;
        }
        history.push(valid.clone());
        valid = next;
        if history.len() > 8 {
            history.remove(0);
        }
    }
    conservative_set(valid, history, root_id, events)
}

#[derive(Debug, Clone)]
struct Visibility {
    members: BTreeSet<String>,
    revoked: BTreeSet<String>,
}

/// Merged visibility: every stored event remains in history, but only events
/// whose signer is a visible member in their parent cut take effect. Adds by a
/// signer that is revoked by a remove the add did not see are excluded, and
/// the people who depended only on those adds lose power. Removes are not
/// subject to that concurrency exclusion: two members that remove each other
/// offline both removals stand once merged.
fn compute_visibility(events: &BTreeMap<String, Event>, root_id: &str) -> Visibility {
    let order = topological_order(events).unwrap_or_default();
    let Some(root) = events.get(root_id) else {
        return Visibility {
            members: BTreeSet::new(),
            revoked: BTreeSet::new(),
        };
    };
    let root_signer = root.signer_id.clone();
    let ancestors = ancestor_map(events, &order);
    let mut effective: HashSet<String> = order.iter().cloned().collect();
    let mut history: Vec<HashSet<String>> = Vec::new();
    for _ in 0..128 {
        let mut next: HashSet<String> = HashSet::new();
        next.insert(root_id.to_string());
        for id in &order {
            if id.as_str() == root_id {
                continue;
            }
            let Some(event) = events.get(id) else {
                continue;
            };
            let members = members_at(event.parents(), &next, events, &ancestors, &root_signer);
            if !members.contains(&event.signer_id) {
                continue;
            }
            if event.op == Op::Add && concurrently_excluded(event, &effective, events, &ancestors) {
                continue;
            }
            next.insert(id.clone());
        }
        if next == effective {
            break;
        }
        history.push(effective.clone());
        effective = next;
        if history.len() > 8 {
            history.remove(0);
        }
    }
    let mut members: BTreeSet<String> = BTreeSet::new();
    members.insert(root_signer);
    let mut revoked = BTreeSet::new();
    for id in &effective {
        let Some(event) = events.get(id) else {
            continue;
        };
        match event.op {
            Op::Add => {
                members.insert(event.target_id.clone());
            }
            Op::Remove => {
                revoked.insert(event.target_id.clone());
            }
            Op::Root => {}
        }
    }
    for target in &revoked {
        members.remove(target);
    }
    Visibility { members, revoked }
}

fn conservative_set(
    mut set: HashSet<String>,
    history: Vec<HashSet<String>>,
    root_id: &str,
    events: &BTreeMap<String, Event>,
) -> HashSet<String> {
    for earlier in history {
        set = set.intersection(&earlier).cloned().collect();
    }
    set.insert(root_id.to_string());
    let snapshot = set.clone();
    set.retain(|id| {
        id == root_id
            || events.get(id).is_some_and(|event| {
                event
                    .parents()
                    .iter()
                    .all(|parent| snapshot.contains(parent))
            })
    });
    set
}

fn ancestor_map(
    events: &BTreeMap<String, Event>,
    order: &[String],
) -> HashMap<String, HashSet<String>> {
    let mut ancestors: HashMap<String, HashSet<String>> = HashMap::new();
    for id in order {
        let Some(event) = events.get(id) else {
            continue;
        };
        let mut set = HashSet::new();
        for parent in event.parents() {
            set.insert(parent.clone());
            if let Some(parent_ancestors) = ancestors.get(parent) {
                set.extend(parent_ancestors.iter().cloned());
            }
        }
        ancestors.insert(id.clone(), set);
    }
    ancestors
}

fn members_at(
    parents: &[String],
    effective: &HashSet<String>,
    events: &BTreeMap<String, Event>,
    ancestors: &HashMap<String, HashSet<String>>,
    root_signer: &str,
) -> BTreeSet<String> {
    let mut cut = HashSet::new();
    for parent in parents {
        cut.insert(parent.clone());
        if let Some(above) = ancestors.get(parent) {
            cut.extend(above.iter().cloned());
        }
    }
    let mut members = BTreeSet::new();
    members.insert(root_signer.to_string());
    let mut revoked = BTreeSet::new();
    for id in &cut {
        if !effective.contains(id) {
            continue;
        }
        let Some(event) = events.get(id) else {
            continue;
        };
        match event.op {
            Op::Add => {
                members.insert(event.target_id.clone());
            }
            Op::Remove => {
                revoked.insert(event.target_id.clone());
            }
            Op::Root => {}
        }
    }
    for target in revoked {
        members.remove(&target);
    }
    members
}

fn concurrently_excluded(
    add: &Event,
    effective: &HashSet<String>,
    events: &BTreeMap<String, Event>,
    ancestors: &HashMap<String, HashSet<String>>,
) -> bool {
    if add.op != Op::Add {
        return false;
    }
    for remove in events.values() {
        if remove.op != Op::Remove
            || !effective.contains(&remove.id)
            || remove.target_id != add.signer_id
        {
            continue;
        }
        let known_to_remove = add.id == remove.id
            || ancestors
                .get(&remove.id)
                .is_some_and(|above| above.contains(&add.id));
        if !known_to_remove {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    fn group(a: &Identity) -> GroupStore {
        GroupStore::create(a).unwrap()
    }

    #[test]
    fn root_add_and_remove() {
        let a = Identity::generate_for_test().unwrap();
        let b = Identity::generate_for_test().unwrap();
        let c = Identity::generate_for_test().unwrap();
        let mut store = group(&a);
        assert!(store.is_member(a.id()));
        let add_b = store.add_member(&a, &b.spki_b64()).unwrap();
        assert!(store.is_member(b.id()));
        let add_c = store.add_member(&a, &c.spki_b64()).unwrap();
        assert!(store.is_member(c.id()));
        // Replay is accepted without duplicating state.
        let before = store.event_count();
        let report = store.merge(&[add_b, add_c]).unwrap();
        assert_eq!(report.accepted, 0);
        assert_eq!(store.event_count(), before);
        store.remove_member(&a, b.id()).unwrap();
        assert!(!store.is_member(b.id()));
        assert_eq!(store.revoked_ids().len(), 1);
    }

    #[test]
    fn rejects_tampered_and_orphaned_events() {
        let a = Identity::generate_for_test().unwrap();
        let b = Identity::generate_for_test().unwrap();
        let mut store = group(&a);
        let good = store.add_member(&a, &b.spki_b64()).unwrap();
        let mut bad = good.clone();
        let mut bytes = b64_decode(&bad.p).unwrap();
        bytes.push(b' ');
        bad.p = b64_encode(&bytes);
        let report = store.merge(&[bad]).unwrap();
        assert_eq!(report.rejected, 1);
        assert!(store.is_member(b.id()));

        let mut orphan = store.envelopes()[0].clone();
        let payload = EventPayload {
            op: "add".into(),
            by: a.spki_b64(),
            who: b.spki_b64(),
            parents: vec!["00".repeat(32)],
            nonce: b64_encode(&random_bytes(16).unwrap()),
        };
        let bytes = serde_json::to_vec(&payload).unwrap();
        orphan.p = b64_encode(&bytes);
        orphan.s = b64_encode(&a.sign(&bytes).unwrap());
        let count = store.event_count();
        let report = store.merge(&[orphan]).unwrap();
        assert_eq!(report.rejected, 1);
        assert_eq!(store.event_count(), count);
    }

    #[test]
    fn cannot_remove_self_or_add_without_membership() {
        let a = Identity::generate_for_test().unwrap();
        let b = Identity::generate_for_test().unwrap();
        let c = Identity::generate_for_test().unwrap();
        let mut store = group(&a);
        assert!(store.remove_member(&a, a.id()).is_err());
        assert!(store.add_member(&b, &c.spki_b64()).is_err());
    }

    #[test]
    fn concurrent_add_by_removed_member_is_excluded_with_successors() {
        let a = Identity::generate_for_test().unwrap();
        let b = Identity::generate_for_test().unwrap();
        let c = Identity::generate_for_test().unwrap();
        let d = Identity::generate_for_test().unwrap();
        let mut base = group(&a);
        let add_b = base.add_member(&a, &b.spki_b64()).unwrap();

        // B builds a concurrent branch: B adds C, C adds D.
        let b_group_events = {
            let mut from_b =
                GroupStore::from_envelopes(base.envelopes().into_iter().collect::<Vec<_>>(), true)
                    .unwrap();
            from_b.add_member(&b, &c.spki_b64()).unwrap();
            let add_d = from_b.add_member(&c, &d.spki_b64()).unwrap();
            (from_b.envelopes(), add_d)
        };
        let (b_events, _) = b_group_events;

        // A concurrently removes B without seeing B's branch.
        base.remove_member(&a, b.id()).unwrap();
        base.merge(&b_events).unwrap();

        assert!(!base.is_member(b.id()));
        assert!(
            !base.is_member(c.id()),
            "concurrent add by revoked signer granted access"
        );
        assert!(
            !base.is_member(d.id()),
            "successor of excluded add granted access"
        );
        assert!(base.is_member(a.id()));
        let _ = add_b;
    }

    #[test]
    fn known_add_survives_removal_but_target_does_not() {
        let a = Identity::generate_for_test().unwrap();
        let b = Identity::generate_for_test().unwrap();
        let c = Identity::generate_for_test().unwrap();
        let mut store = group(&a);
        store.add_member(&a, &b.spki_b64()).unwrap();
        // B adds C, then A removes B after seeing the event.
        let mut from_b = store.clone();
        let add_c = from_b.add_member(&b, &c.spki_b64()).unwrap();
        store.merge(&[add_c]).unwrap();
        store.remove_member(&a, b.id()).unwrap();
        assert!(!store.is_member(b.id()));
        assert!(
            store.is_member(c.id()),
            "add known to the remover should survive"
        );
    }

    #[test]
    fn independent_root_is_rejected() {
        let a = Identity::generate_for_test().unwrap();
        let b = Identity::generate_for_test().unwrap();
        let mut left = group(&a);
        let right = group(&b);
        left.add_member(&a, &Identity::generate_for_test().unwrap().spki_b64())
            .unwrap();
        assert!(left.merge(&right.envelopes()).is_err());
    }

    #[test]
    fn mutual_offline_removals_both_take_effect() {
        let a = Identity::generate_for_test().unwrap();
        let b = Identity::generate_for_test().unwrap();
        let mut base = group(&a);
        base.add_member(&a, &b.spki_b64()).unwrap();

        // A and B remove each other while offline. Each remove is valid in its
        // own causal cut, so neither may be discarded as "concurrent".
        let mut from_a = base.clone();
        from_a.remove_member(&a, b.id()).unwrap();
        let mut from_b = base.clone();
        from_b.remove_member(&b, a.id()).unwrap();

        let mut merged = from_a.clone();
        merged.merge(&from_b.envelopes()).unwrap();
        assert!(!merged.is_member(a.id()));
        assert!(!merged.is_member(b.id()));
        assert!(merged.revoked_ids().contains(a.id()));
        assert!(merged.revoked_ids().contains(b.id()));
        assert!(merged.event_count() >= 4);

        // The reverse merge order produces the same closure.
        let mut reverse = from_b;
        reverse.merge(&from_a.envelopes()).unwrap();
        assert_eq!(reverse.members(), merged.members());
        assert_eq!(reverse.revoked_ids(), merged.revoked_ids());
        assert_eq!(reverse.event_count(), merged.event_count());
    }

    #[test]
    fn merge_order_does_not_change_membership() {
        let a = Identity::generate_for_test().unwrap();
        let b = Identity::generate_for_test().unwrap();
        let c = Identity::generate_for_test().unwrap();
        let base = group(&a);
        let mut left = base.clone();
        left.add_member(&a, &b.spki_b64()).unwrap();
        let mut right = base.clone();
        right.add_member(&a, &c.spki_b64()).unwrap();
        let mut left_events = left.envelopes();
        let right_events = right.envelopes();
        left_events.extend(right_events.iter().cloned());
        let mut forward = GroupStore::from_envelopes(left_events.clone(), true).unwrap();
        left_events.reverse();
        let backward = GroupStore::from_envelopes(left_events, true).unwrap();
        assert_eq!(forward.members(), backward.members());
        assert!(forward.is_member(b.id()));
        assert!(forward.is_member(c.id()));
        // Both branches stay in history and merge idempotently.
        let before = forward.event_count();
        forward.merge(&right_events).unwrap();
        assert_eq!(forward.event_count(), before);
    }

    #[test]
    fn excluded_branch_stays_in_history_for_later_closure() {
        let a = Identity::generate_for_test().unwrap();
        let b = Identity::generate_for_test().unwrap();
        let c = Identity::generate_for_test().unwrap();
        let d = Identity::generate_for_test().unwrap();
        let mut base = group(&a);
        base.add_member(&a, &b.spki_b64()).unwrap();

        let mut from_b = base.clone();
        from_b.add_member(&b, &c.spki_b64()).unwrap();
        let add_d = from_b.add_member(&c, &d.spki_b64()).unwrap();
        let branch = from_b.envelopes();
        assert_eq!(branch.len(), 4);

        base.remove_member(&a, b.id()).unwrap();
        base.merge(&branch).unwrap();
        assert!(!base.is_member(c.id()));
        assert!(!base.is_member(d.id()));
        // Ineffective but locally valid events remain, so another peer that
        // later offers the same closed history converges to the same result.
        assert_eq!(base.event_count(), 5);
        let stored = base.envelopes();
        assert!(stored.iter().any(|envelope| envelope.p == add_d.p));

        // A new event references both heads (A's remove and the retained leaf),
        // leaving one head and keeping the closure intact.
        base.add_member(&a, &Identity::generate_for_test().unwrap().spki_b64())
            .unwrap();
        assert_eq!(base.heads().len(), 1);
        assert!(!base.is_member(b.id()));
        assert!(!base.is_member(c.id()));
        assert!(!base.is_member(d.id()));
    }

    #[test]
    fn parents_are_heads_not_entire_history() {
        let a = Identity::generate_for_test().unwrap();
        let b = Identity::generate_for_test().unwrap();
        let c = Identity::generate_for_test().unwrap();
        let base = group(&a);
        let mut left = base.clone();
        left.add_member(&a, &b.spki_b64()).unwrap();
        let mut right = base.clone();
        right.add_member(&a, &c.spki_b64()).unwrap();
        left.merge(&right.envelopes()).unwrap();
        assert_eq!(left.heads().len(), 2);
        left.add_member(&a, &Identity::generate_for_test().unwrap().spki_b64())
            .unwrap();
        assert_eq!(left.heads().len(), 1);
        let last = left.envelopes().last().unwrap().clone();
        let event = parse_event(&last).unwrap();
        assert_eq!(event.parents().len(), 2);
    }
}
