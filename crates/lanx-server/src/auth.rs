//! 服务端鉴权表：启动时预计算 token 摘要，运行时以常量时间比较摘要
//! agent_id 是公开标识，秘密只在 token 中，因此 token 摘要统一经过常量时间比较
//!
//! Server authentication table that precomputes token digests at startup and compares digests in constant time
//! The agent_id is a public identifier and only the token is secret, so token digests go through a constant-time comparison

use std::collections::HashMap;
use std::fmt;

use lanx_proto::{constant_time_eq_digest, is_valid_token, token_digest};

use crate::config::AgentCredential;

/// 未知 agent 使用的虚拟摘要来源，保证未知 agent 也执行一次定长比较
/// Source of the virtual digest used for unknown agents so they still run one fixed-length comparison
const VIRTUAL_TOKEN: &str = "lanx-virtual-token-for-an-unknown-agent";

/// 已配置 agent 的 token 摘要表
/// Token digest table of the configured agents
pub struct TokenSet {
    entries: HashMap<String, [u8; 32]>,
    virtual_digest: [u8; 32],
}

impl TokenSet {
    /// 从配置中的 agent 凭据构建摘要表
    /// Build the digest table from the agent credentials in the configuration
    pub fn from_agents(agents: &[AgentCredential]) -> Self {
        let entries = agents
            .iter()
            .map(|agent| (agent.agent_id.clone(), token_digest(&agent.token)))
            .collect();
        Self {
            entries,
            virtual_digest: token_digest(VIRTUAL_TOKEN),
        }
    }

    /// 判断 agent_id 是否在配置中
    /// Check whether an agent_id is configured
    pub fn contains_agent(&self, agent_id: &str) -> bool {
        self.entries.contains_key(agent_id)
    }

    /// 校验 agent_id 与 token，token 先做格式检查再求摘要并常量时间比较
    /// Authenticate an agent_id and token; the token is format-checked, hashed and compared in constant time
    pub fn authenticate(&self, agent_id: &str, token: &str) -> bool {
        self.authenticate_using(agent_id, token, constant_time_eq_digest)
    }

    /// 使用可注入的比较函数完成鉴权，未知 agent 与固定虚拟摘要比较后仍返回 false
    /// Authenticate with an injectable comparison; an unknown agent is compared against the fixed virtual digest and still returns false
    fn authenticate_using(
        &self,
        agent_id: &str,
        token: &str,
        mut equals: impl FnMut(&[u8; 32], &[u8; 32]) -> bool,
    ) -> bool {
        if !is_valid_token(token) {
            return false;
        }
        let digest = token_digest(token);
        let expected = self.entries.get(agent_id).copied();
        let candidate = expected.unwrap_or(self.virtual_digest);
        let equal = equals(&candidate, &digest);
        equal && expected.is_some()
    }
}

impl fmt::Debug for TokenSet {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TokenSet")
            .field("agents", &self.entries.len())
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use lanx_proto::constant_time_eq_digest;

    use super::TokenSet;
    use crate::config::AgentCredential;

    const TOKEN_A: &str = "example-token-0123456789abcdef0123456789abcdef";
    const TOKEN_B: &str = "example-token-fedcba9876543210fedcba9876543210";

    fn credential(agent_id: &str, token: &str) -> AgentCredential {
        AgentCredential {
            agent_id: agent_id.to_owned(),
            token: token.to_owned(),
        }
    }

    fn token_set() -> TokenSet {
        TokenSet::from_agents(&[credential("example", TOKEN_A), credential("other", TOKEN_B)])
    }

    #[test]
    fn accepts_only_the_matching_agent_and_token() {
        let set = token_set();
        assert!(set.authenticate("example", TOKEN_A));
        assert!(set.authenticate("other", TOKEN_B));
        assert!(!set.authenticate("example", TOKEN_B));
        assert!(!set.authenticate("other", TOKEN_A));
    }

    #[test]
    fn rejects_unknown_agents_and_malformed_tokens() {
        let set = token_set();
        assert!(!set.authenticate("unknown", TOKEN_A));
        assert!(!set.authenticate("example", "short-token"));
        assert!(!set.authenticate("example", ""));
        assert!(!set.contains_agent("unknown"));
        assert!(set.contains_agent("example"));
    }

    #[test]
    fn performs_one_digest_comparison_for_known_and_unknown_agents() {
        let set = token_set();
        for agent_id in ["example", "unknown"] {
            let mut calls = 0;
            let accepted = set.authenticate_using(agent_id, TOKEN_A, |left, right| {
                calls += 1;
                constant_time_eq_digest(left, right)
            });
            assert_eq!(calls, 1, "{agent_id}");
            assert_eq!(accepted, agent_id == "example");
        }
    }

    #[test]
    fn skips_the_comparison_for_a_malformed_token() {
        let set = token_set();
        let mut calls = 0;
        assert!(!set.authenticate_using("example", "short", |_, _| {
            calls += 1;
            true
        }));
        assert_eq!(calls, 0);
    }

    #[test]
    fn debug_output_hides_the_digests() {
        let rendered = format!("{:?}", token_set());
        assert!(rendered.contains("agents: 2"));
        assert!(!rendered.contains(TOKEN_A));
        assert!(!rendered.contains(TOKEN_B));
    }
}
