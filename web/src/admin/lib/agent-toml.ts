// agent.toml 片段生成：把一次性返回的 agent_id 与 token 组装成可保存的配置文本
// agent.toml snippet builder: turn the one-time agent_id and token into a saveable config text

const LOOPBACK_HOSTS = new Set(["localhost", "127.0.0.1", "::1"]);

function escapeTomlString(value: string): string {
	// agent_id 与 token 受协议字符集约束，这里只转义反斜杠和双引号以覆盖任意输入
	// agent_id and token follow protocol character rules; escape only backslashes and quotes to cover arbitrary input
	return value.replace(/\\/g, "\\\\").replace(/"/g, '\\"');
}

export function isLoopbackHost(hostname: string): boolean {
	const normalized = hostname
		.trim()
		.toLowerCase()
		.replace(/^\[/, "")
		.replace(/\]$/, "");
	return LOOPBACK_HOSTS.has(normalized);
}

// 明文协议访问非回环主机时 Agent 要求显式 allow_insecure，片段提前带上该字段
// Agents require allow_insecure for plaintext targets on non-loopback hosts, so the snippet adds it up front
export function needsAllowInsecure(target: string): boolean {
	try {
		const url = new URL(target);
		return (
			(url.protocol === "http:" ||
				url.protocol === "ws:" ||
				url.protocol === "tcp:") &&
			!isLoopbackHost(url.hostname)
		);
	} catch {
		return false;
	}
}

export function buildAgentToml({
	agentId,
	token,
	origin,
	servers,
	allowInsecure,
}: {
	agentId: string;
	token: string;
	origin?: string;
	servers?: string[];
	allowInsecure?: boolean;
}): string {
	const targets =
		servers && servers.length > 0 ? servers : origin ? [origin] : [""];
	const lines =
		targets.length > 1
			? [
					`servers = [${targets.map((url) => `"${escapeTomlString(url)}"`).join(", ")}]`,
				]
			: [`server = "${escapeTomlString(targets[0])}"`];
	const shouldAllowInsecure =
		allowInsecure ?? targets.some((url) => needsAllowInsecure(url));
	if (shouldAllowInsecure) {
		lines.push("allow_insecure = true");
	}
	lines.push(`agent_id = "${escapeTomlString(agentId)}"`);
	lines.push(`token = "${escapeTomlString(token)}"`);
	return `${lines.join("\n")}\n`;
}
