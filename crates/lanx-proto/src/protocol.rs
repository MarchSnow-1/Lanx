//! 连接层消息信封
//! Message envelopes used by the connection layer

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::{AgentReport, MAX_SERVICE_ACTIONS, ServiceAction, ValidationError};

/// 服务端对认证或上报的确认
/// Server acknowledgement for authentication or a report
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ack {
    /// 是否成功
    /// Whether the request succeeded
    pub ok: bool,
    /// 服务端处理时刻的 Unix 毫秒时间戳
    /// Unix timestamp in milliseconds when the server handled the request
    pub server_time_ms: u64,
    /// 可选的简短说明，失败时不暴露内部细节
    /// Optional short message; failures do not expose internal details
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    /// 当前启用的服务动作，字段存在时序列化
    /// Currently enabled service actions, serialized when the field exists
    #[serde(default)]
    pub actions: Vec<ServiceAction>,
    /// 服务动作修订号，字段存在时序列化
    /// Service action revision, serialized when the field exists
    #[serde(default)]
    pub actions_revision: u64,
    /// 服务端下发的可选上报间隔（秒），未配置时省略；Agent 本地显式配置时优先本地值
    /// Optional report interval in seconds pushed by the server; omitted when unset; local Agent config overrides it
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub report_interval_seconds: Option<u64>,
    /// 服务端基于无状态哈希相位计算的本轮下次上报延迟（毫秒）
    /// Stateless hash-phase delay in milliseconds for the next report cycle
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_report_delay_ms: Option<u64>,
}

impl Ack {
    /// 构造成功确认
    /// Build a success acknowledgement
    pub fn ok(server_time_ms: u64) -> Self {
        Self {
            ok: true,
            server_time_ms,
            message: None,
            actions: Vec::new(),
            actions_revision: 0,
            report_interval_seconds: None,
            next_report_delay_ms: None,
        }
    }

    /// 构造携带服务动作与修订号的成功确认
    /// Build a success acknowledgement carrying service actions and their revision
    pub fn ok_with_actions(
        server_time_ms: u64,
        actions: Vec<ServiceAction>,
        actions_revision: u64,
    ) -> Self {
        Self {
            ok: true,
            server_time_ms,
            message: None,
            actions,
            actions_revision,
            report_interval_seconds: None,
            next_report_delay_ms: None,
        }
    }

    /// 构造失败确认
    /// Build a failure acknowledgement
    pub fn err(server_time_ms: u64, message: impl Into<String>) -> Self {
        Self {
            ok: false,
            server_time_ms,
            message: Some(message.into()),
            actions: Vec::new(),
            actions_revision: 0,
            report_interval_seconds: None,
            next_report_delay_ms: None,
        }
    }

    /// 为已有确认附加服务动作与修订号
    /// Attach service actions and their revision to an existing acknowledgement
    pub fn with_actions(mut self, actions: Vec<ServiceAction>, actions_revision: u64) -> Self {
        self.actions = actions;
        self.actions_revision = actions_revision;
        self
    }

    /// 为已有确认附加可选上报间隔（秒）
    /// Attach an optional report interval (seconds) to an existing acknowledgement
    pub fn with_report_interval(mut self, report_interval_seconds: Option<u64>) -> Self {
        self.report_interval_seconds = report_interval_seconds;
        self
    }

    /// 为已有确认附加本轮下次上报延迟（毫秒）
    /// Attach the scheduled delay (milliseconds) before the next report
    pub fn with_next_report_delay(mut self, next_report_delay_ms: Option<u64>) -> Self {
        self.next_report_delay_ms = next_report_delay_ms;
        self
    }

    /// 校验动作数量上限与每个动作的字段
    /// Validate the action count limit and every action field
    pub fn validate(&self) -> Result<(), ValidationError> {
        if self.actions.len() > MAX_SERVICE_ACTIONS {
            return Err(ValidationError::new("actions", "contains too many entries"));
        }
        for action in &self.actions {
            action.validate()?;
        }
        Ok(())
    }
}

/// 探针发往服务端的消息，用于 TCP 长连接与 WebSocket 文本帧
/// Messages sent from the agent to the server over TCP long connections and WebSocket text frames
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[allow(clippy::large_enum_variant)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ClientMessage {
    /// 首条消息：声明 agent_id、token 与可选版本号（用于握手期能力协商）
    /// First message: declares agent_id, token and optional version (for handshake capability negotiation)
    Auth {
        agent_id: String,
        token: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        agent_version: Option<String>,
    },
    /// 后续消息：携带一份采集上报
    /// Following messages: carry one collected report
    Report { report: AgentReport },
}

impl ClientMessage {
    /// 构造不含版本号的认证消息（兼容既有调用方）
    /// Build an authentication message without version (compatible with existing callers)
    pub fn auth(agent_id: impl Into<String>, token: impl Into<String>) -> Self {
        Self::Auth {
            agent_id: agent_id.into(),
            token: token.into(),
            agent_version: None,
        }
    }

    /// 构造携带探针版本号的认证消息
    /// Build an authentication message carrying the agent version
    pub fn auth_with_version(
        agent_id: impl Into<String>,
        token: impl Into<String>,
        agent_version: impl Into<String>,
    ) -> Self {
        Self::Auth {
            agent_id: agent_id.into(),
            token: token.into(),
            agent_version: Some(agent_version.into()),
        }
    }

    /// 构造上报消息
    /// Build a report message
    pub fn report(report: AgentReport) -> Self {
        Self::Report { report }
    }
}

impl fmt::Debug for ClientMessage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Auth {
                agent_id,
                token: _,
                agent_version,
            } => f
                .debug_struct("Auth")
                .field("agent_id", agent_id)
                .field("token", &"<redacted>")
                .field("agent_version", agent_version)
                .finish(),
            Self::Report { report } => f.debug_struct("Report").field("report", report).finish(),
        }
    }
}

/// 服务端发往探针的消息
/// Messages sent from the server to the agent
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ServerMessage {
    /// 对认证消息的回应
    /// Response to an authentication message
    Auth(Ack),
    /// 对上报消息的回应
    /// Response to a report message
    Ack(Ack),
    /// 协议层错误，连接随后关闭
    /// Protocol level error; the connection is closed afterwards
    Error { message: String },
}
