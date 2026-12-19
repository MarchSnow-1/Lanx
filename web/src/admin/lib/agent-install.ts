// Agent 一键安装命令生成：按安装脚本支持的参数与环境变量生成 Linux、macOS 和 Windows 单行命令
// Agent install command builder: generate single-line Linux, macOS and Windows commands using the flags and environment variables supported by the installers

export type AgentInstallOs = "linux" | "macos" | "windows";

const INSTALL_SCRIPT_BASE =
	"https://raw.githubusercontent.com/MarchSnow-1/Lanx/main/scripts";

export interface AgentInstallValues {
	origin?: string;
	servers?: string[];
	agentId: string;
	token: string;
	lang?: string;
	autoUpdate?: boolean;
	allowInsecure?: boolean;
}

// 根据网页语言选择安装脚本输出语言：简繁中统一使用简中（zh），其余使用英文（en）
// Pick the installer language from the page locale: Simplified and Traditional Chinese use zh, all others use en
export function resolveInstallScriptLang(locale?: string): "zh" | "en" {
	if (!locale) return "en";
	return locale.trim().toLowerCase().startsWith("zh") ? "zh" : "en";
}

// POSIX shell 单引号内不展开变量；值中的单引号按 shell 规则拆开并用引号拼接
// POSIX single quotes keep values literal; an embedded single quote is split and rejoined with quoting
function shellQuote(value: string): string {
	return `'${value.replace(/'/g, "'\"'\"'")}'`;
}

// PowerShell 单引号字符串只把两个连续单引号视为转义，反引号与 $ 在单引号内保持字面值
// PowerShell single-quoted strings escape only doubled single quotes; backticks and $ stay literal inside them
function powershellQuote(value: string): string {
	return `'${value.replace(/'/g, "''")}'`;
}

export function buildAgentInstallCommand(
	os: AgentInstallOs,
	{
		origin,
		servers,
		agentId,
		token,
		lang,
		autoUpdate = true,
		allowInsecure = false,
	}: AgentInstallValues,
): string {
	const scriptBase = INSTALL_SCRIPT_BASE;
	const targets =
		servers && servers.length > 0 ? servers : origin ? [origin] : [""];
	const isMulti = targets.length > 1;
	const serverValue = isMulti ? targets.join(",") : targets[0];
	if (os === "windows") {
		const serverEnv = isMulti
			? `$env:LANX_SERVERS=${powershellQuote(serverValue)}`
			: `$env:LANX_SERVER=${powershellQuote(serverValue)}`;
		return [
			"$env:LANX_ROLE='agent'",
			serverEnv,
			`$env:LANX_AGENT_ID=${powershellQuote(agentId)}`,
			`$env:LANX_TOKEN=${powershellQuote(token)}`,
			`irm ${scriptBase}/install.ps1 -UseBasicParsing | iex`,
		].join("; ");
	}
	const scriptLang = resolveInstallScriptLang(lang);
	const serverFlag = isMulti ? "--servers" : "--server";
	const updateFlag = autoUpdate ? "--auto-update" : "--no-auto-update";
	const insecureFlag = allowInsecure ? " --allow-insecure" : "";
	return `curl -fsSL ${scriptBase}/install.sh | sudo sh -s -- agent --lang ${scriptLang} ${updateFlag}${insecureFlag} ${serverFlag} ${shellQuote(serverValue)} --agent-id ${shellQuote(agentId)} --token ${shellQuote(token)}`;
}
