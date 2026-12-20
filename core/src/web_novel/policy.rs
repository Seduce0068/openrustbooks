use std::collections::{HashMap, HashSet};
use std::net::IpAddr;

use serde::{Deserialize, Serialize};
use url::{Host, Url};

use super::{
    DEFAULT_CIRCUIT_BREAKER_COOLDOWN_MS, DEFAULT_MAX_EPISODES_PER_SESSION, MAX_CONSECUTIVE_ERRORS,
    MIN_HOST_INTERVAL_MS, WebNovelError,
};

/// 自動収集を明示禁止している既定拒否ホスト（fail-closed、バイパス実装なし）。
const DENIED_AUTO_FETCH_HOSTS: &[&str] = &["pixiv.net", "www.pixiv.net", "novel.pixiv.net"];

/// 外部フェッチ時のサーバ負荷配慮ポリシー（ADR-0371）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PoliteFetchPolicy {
    /// 同一ホストへの最小間隔（ms）。常に `MIN_HOST_INTERVAL_MS` 以上へクランプする。
    pub min_interval_ms: u64,
    /// 1 セッションで許容する最大取得話数。
    pub max_episodes_per_session: usize,
    /// 429 / 503 / 403 受信時の既定クールダウン（ms）。
    pub circuit_breaker_cooldown_ms: u64,
    /// 明示オプトイン状態（既定 `false`）。
    pub enabled: bool,
}

impl Default for PoliteFetchPolicy {
    fn default() -> Self {
        Self {
            min_interval_ms: MIN_HOST_INTERVAL_MS,
            max_episodes_per_session: DEFAULT_MAX_EPISODES_PER_SESSION,
            circuit_breaker_cooldown_ms: DEFAULT_CIRCUIT_BREAKER_COOLDOWN_MS,
            enabled: false,
        }
    }
}

impl PoliteFetchPolicy {
    /// 下限を強制してポリシーを生成する。
    pub fn new(min_interval_ms: u64, max_episodes_per_session: usize, enabled: bool) -> Self {
        Self {
            min_interval_ms: min_interval_ms.max(MIN_HOST_INTERVAL_MS),
            max_episodes_per_session: max_episodes_per_session.max(1),
            circuit_breaker_cooldown_ms: DEFAULT_CIRCUIT_BREAKER_COOLDOWN_MS,
            enabled,
        }
    }
}

/// 自動取得を明示禁止しているホストかを fail-closed で判定する。
pub fn is_auto_fetch_denied_host(host: &str) -> bool {
    let normalized = host.trim().trim_end_matches('.').to_ascii_lowercase();
    DENIED_AUTO_FETCH_HOSTS
        .iter()
        .any(|denied| normalized == *denied || normalized.ends_with(&format!(".{denied}")))
}

/// リクエスト実行可否の判定結果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FetchDecision {
    Allow,
    DisabledByPolicy,
    DeniedHost,
    SessionLimitReached,
    CircuitOpen { retry_after_ms: u64 },
    RateLimited { wait_ms: u64 },
}

/// ホスト単位のレート制限・サーキットブレーカー状態（単一同時接続想定）。
#[derive(Debug, Clone)]
pub struct HostRateLimiter {
    policy: PoliteFetchPolicy,
    last_request_ms: HashMap<String, u64>,
    blocked_until_ms: HashMap<String, u64>,
    consecutive_errors: HashMap<String, usize>,
    fetched_episode_ids: HashSet<String>,
    session_requests: usize,
}

impl HostRateLimiter {
    fn effective_min_interval_ms(&self) -> u64 {
        self.policy.min_interval_ms.max(MIN_HOST_INTERVAL_MS)
    }

    pub fn new(policy: PoliteFetchPolicy) -> Self {
        Self {
            policy,
            last_request_ms: HashMap::new(),
            blocked_until_ms: HashMap::new(),
            consecutive_errors: HashMap::new(),
            fetched_episode_ids: HashSet::new(),
            session_requests: 0,
        }
    }

    /// 既取得エピソード ID を登録し、差分取得時の再取得を防ぐ。
    pub fn mark_episode_fetched(&mut self, episode_id: impl Into<String>) {
        self.fetched_episode_ids.insert(episode_id.into());
    }

    pub fn should_skip_episode(&self, episode_id: &str) -> bool {
        self.fetched_episode_ids.contains(episode_id)
    }

    /// 指定ホストへのリクエスト可否を判定する（副作用なし）。
    pub fn check(&self, host: &str, now_ms: u64) -> FetchDecision {
        if !self.policy.enabled {
            return FetchDecision::DisabledByPolicy;
        }
        let normalized = host.trim().trim_end_matches('.').to_ascii_lowercase();
        if normalized.is_empty() || is_auto_fetch_denied_host(&normalized) {
            return FetchDecision::DeniedHost;
        }
        if self.session_requests >= self.policy.max_episodes_per_session {
            return FetchDecision::SessionLimitReached;
        }
        if let Some(&until) = self.blocked_until_ms.get(&normalized)
            && now_ms < until
        {
            return FetchDecision::CircuitOpen {
                retry_after_ms: until - now_ms,
            };
        }
        if let Some(&last) = self.last_request_ms.get(&normalized) {
            let elapsed = now_ms.saturating_sub(last);
            let min_interval_ms = self.effective_min_interval_ms();
            if elapsed < min_interval_ms {
                return FetchDecision::RateLimited {
                    wait_ms: min_interval_ms - elapsed,
                };
            }
        }
        FetchDecision::Allow
    }

    /// 実際にリクエストを開始した時刻を記録する。
    pub fn record_request(&mut self, host: &str, now_ms: u64) {
        let normalized = host.trim().trim_end_matches('.').to_ascii_lowercase();
        self.last_request_ms.insert(normalized, now_ms);
        self.session_requests += 1;
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn remaining_session_requests(&self) -> usize {
        self.policy
            .max_episodes_per_session
            .saturating_sub(self.session_requests)
    }

    /// HTTP 応答ステータスに応じてサーキットブレーカーを閉じる（`429`/`503`/`403` は即時、連続 5xx はしきい値到達時）。
    pub fn record_response_status(
        &mut self,
        host: &str,
        status: u16,
        now_ms: u64,
        retry_after_secs: Option<u64>,
    ) {
        let normalized = host.trim().trim_end_matches('.').to_ascii_lowercase();
        if (200..400).contains(&status) {
            self.consecutive_errors.remove(&normalized);
            return;
        }
        if matches!(status, 403 | 429 | 503) {
            let header_ms = retry_after_secs.map(|s| s.saturating_mul(1_000));
            let cooldown_ms = header_ms
                .unwrap_or(self.policy.circuit_breaker_cooldown_ms)
                .max(self.effective_min_interval_ms());
            self.blocked_until_ms
                .insert(normalized.clone(), now_ms.saturating_add(cooldown_ms));
            self.consecutive_errors
                .insert(normalized, MAX_CONSECUTIVE_ERRORS);
            return;
        }
        if (500..600).contains(&status) {
            let count = self
                .consecutive_errors
                .entry(normalized.clone())
                .and_modify(|c| *c = c.saturating_add(1))
                .or_insert(1);
            if *count >= MAX_CONSECUTIVE_ERRORS {
                let header_ms = retry_after_secs.map(|s| s.saturating_mul(1_000));
                let cooldown_ms = header_ms
                    .unwrap_or(self.policy.circuit_breaker_cooldown_ms)
                    .max(self.effective_min_interval_ms());
                self.blocked_until_ms
                    .insert(normalized, now_ms.saturating_add(cooldown_ms));
            }
        }
    }
}

/// 差分取得用のキャッシュメタデータ。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct EpisodeCacheEntry {
    pub episode_id: String,
    #[serde(default)]
    pub etag: Option<String>,
    #[serde(default)]
    pub last_modified: Option<String>,
}

/// SSRF 対策: 非公開・ローカル・予約済み・IPv4-mapped IPv6 アドレスを fail-closed で拒否する。
pub fn is_disallowed_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let octets = v4.octets();
            let is_cgnat = octets[0] == 100 && (octets[1] & 0b1100_0000) == 64;
            let is_benchmarking = octets[0] == 198 && (octets[1] == 18 || octets[1] == 19);
            let is_reserved = octets[0] >= 240 || octets[0] == 0;
            v4.is_private()
                || v4.is_loopback()
                || v4.is_link_local()
                || v4.is_unspecified()
                || v4.is_broadcast()
                || v4.is_multicast()
                || v4.is_documentation()
                || is_cgnat
                || is_benchmarking
                || is_reserved
        }
        IpAddr::V6(v6) => {
            let segs = v6.segments();
            let is_ula = (segs[0] & 0xfe00) == 0xfc00;
            let is_link_local = (segs[0] & 0xffc0) == 0xfe80;
            let is_site_local = (segs[0] & 0xffc0) == 0xfec0;
            let is_documentation = segs[0] == 0x2001 && segs[1] == 0x0db8;
            let is_v4_mapped_or_compat = v6.to_ipv4_mapped().is_some() || v6.to_ipv4().is_some();
            v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_multicast()
                || is_ula
                || is_link_local
                || is_site_local
                || is_documentation
                || is_v4_mapped_or_compat
        }
    }
}

fn is_disallowed_domain(domain: &str) -> bool {
    let normalized = domain.trim().trim_end_matches('.').to_ascii_lowercase();
    if normalized.is_empty() {
        return true;
    }
    if normalized == "localhost"
        || normalized.ends_with(".localhost")
        || normalized.ends_with(".local")
        || normalized.ends_with(".localdomain")
        || normalized.ends_with(".internal")
    {
        return true;
    }
    if let Ok(ip) = normalized.parse::<IpAddr>() {
        return is_disallowed_ip(ip);
    }
    false
}

/// 外部フェッチ用の fail-closed URL 検証（HTTPS のみ・userinfo 禁止・SSRF/禁止ホスト拒否）。
pub fn validate_public_https_url(raw: &str) -> Result<Url, WebNovelError> {
    let trimmed = raw.trim();
    let parsed = Url::parse(trimmed).map_err(|_| WebNovelError::InvalidSourceUrl)?;
    if parsed.scheme() != "https" || !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(WebNovelError::InvalidSourceUrl);
    }
    let Some(host) = parsed.host() else {
        return Err(WebNovelError::InvalidSourceUrl);
    };
    match host {
        Host::Domain(domain) => {
            if is_disallowed_domain(domain) {
                return Err(WebNovelError::DisallowedAddress);
            }
            if is_auto_fetch_denied_host(domain) {
                return Err(WebNovelError::DeniedHost);
            }
        }
        Host::Ipv4(v4) => {
            if is_disallowed_ip(IpAddr::V4(v4)) {
                return Err(WebNovelError::DisallowedAddress);
            }
        }
        Host::Ipv6(v6) => {
            if is_disallowed_ip(IpAddr::V6(v6)) {
                return Err(WebNovelError::DisallowedAddress);
            }
        }
    }
    Ok(parsed)
}

/// 既存章数と目次話数から、今回取得すべき新着範囲を判定する純粋関数。
///
/// 戻り値は `(new_total_count, fetch_count, truncated)`。
pub fn compute_new_episode_slice(
    total_episodes: usize,
    existing_chapters: usize,
    max_episodes: usize,
) -> (usize, usize, bool) {
    let new_total = total_episodes.saturating_sub(existing_chapters);
    let limit = max_episodes.max(1);
    let fetch_count = new_total.min(limit);
    let truncated = new_total > limit;
    (new_total, fetch_count, truncated)
}
