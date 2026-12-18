// 前台通用格式化、国家名称与字节转换工具
//
// Shared dashboard utilities for formatting, country names and byte conversion

import { type ClassValue, clsx } from "clsx";
import { twMerge } from "tailwind-merge";
import type { NezhaAPISafe } from "@/lib/drivers/types";
import { getRuntimeConfig } from "@/lib/runtime-config";

// 通用类名合并与前端展示格式化工具，表单字段与 NezhaDash 组件保持语义一致
// Shared class-name merge and dashboard formatting helpers keeping field semantics aligned with NezhaDash components
export function cn(...inputs: ClassValue[]) {
	return twMerge(clsx(inputs));
}

function toPercentage(used: number, total: number) {
	if (total <= 0) return 0;
	return (used / total) * 100;
}

export function getSpeedUnitLabel(): string {
	const { speed_unit, size_unit } = getRuntimeConfig();
	if (speed_unit === "bits") return "Mbps";
	return size_unit === "decimal" ? "MB/s" : "MiB/s";
}

function toMegaSpeed(bytesPerSec: number): number {
	const { speed_unit, size_unit } = getRuntimeConfig();
	if (speed_unit === "bits") {
		return (bytesPerSec * 8) / 1_000_000;
	}
	const divisor = size_unit === "decimal" ? 1_000_000 : 1024 * 1024;
	return bytesPerSec / divisor;
}

function speedCarry(mega: number): { value: number; label: string } {
	const label = getSpeedUnitLabel();
	const k = label === "MiB/s" ? 1024 : 1000;
	if (mega >= k) {
		return { value: mega / k, label: label.replace("M", "G") };
	}
	return { value: mega, label };
}

function truncate(value: number, digits: number): string {
	const p = 10 ** digits;
	return (Math.floor(value * p + 1e-9) / p).toFixed(digits);
}

// 小卡片：固定 3 位有效数字（截断不进位），到 1000 进位 Gbps
// Compact card: 3 significant digits (truncated), carry to G at 1000
export function formatSpeedCompact(mega: number): string {
	const { value, label } = speedCarry(mega);
	const digits = value < 10 ? 2 : value < 100 ? 1 : 0;
	return `${truncate(value, digits)}${label}`;
}

// 长卡片：固定两位小数，正常进位
// Long card: two decimals with normal carry
export function formatSpeedLong(mega: number): string {
	const { value, label } = speedCarry(mega);
	return `${value.toFixed(2)}${label}`;
}

export function formatNezhaInfo(serverInfo: NezhaAPISafe) {
	const host = serverInfo.host;
	const status = serverInfo.status;
	return {
		...serverInfo,
		cpu: status.CPU,
		process: status.ProcessCount || 0,
		up: toMegaSpeed(status.NetOutSpeed || 0),
		down: toMegaSpeed(status.NetInSpeed || 0),
		last_active_time_string: serverInfo.last_active
			? new Date(serverInfo.last_active * 1000).toLocaleString()
			: "",
		boot_time: host.BootTime,
		boot_time_string: host.BootTime
			? new Date(host.BootTime * 1000).toLocaleString()
			: "",
		online: serverInfo.online_status,
		uptime: status.Uptime || 0,
		version: host.Version || null,
		tcp: status.TcpConnCount || 0,
		udp: status.UdpConnCount || 0,
		arch: host.Arch || "",
		mem_total: host.MemTotal || 0,
		swap_total: host.SwapTotal || 0,
		disk_total: host.DiskTotal || 0,
		platform: host.Platform || "",
		platform_version: host.PlatformVersion || "",
		mem: toPercentage(status.MemUsed, host.MemTotal),
		swap: toPercentage(status.SwapUsed, host.SwapTotal),
		disk: toPercentage(status.DiskUsed, host.DiskTotal),
		stg: toPercentage(status.DiskUsed, host.DiskTotal),
		net_out_transfer: status.NetOutTransfer || 0,
		net_in_transfer: status.NetInTransfer || 0,
		country_code: host.CountryCode || "",
		cpu_info: host.CPU || [],
		load_1: typeof status.Load1 === "number" ? status.Load1.toFixed(2) : null,
		load_5: typeof status.Load5 === "number" ? status.Load5.toFixed(2) : null,
		load_15:
			typeof status.Load15 === "number" ? status.Load15.toFixed(2) : null,
	};
}

export function formatBytes(bytes: number, decimals = 2) {
	if (!bytes) return "0 Bytes";
	const decimal = getRuntimeConfig().size_unit === "decimal";
	const k = decimal ? 1000 : 1024;
	const dm = decimals < 0 ? 0 : decimals;
	const sizes = decimal
		? ["B", "KB", "MB", "GB", "TB", "PB", "EB", "ZB", "YB"]
		: ["Bytes", "KiB", "MiB", "GiB", "TiB", "PiB", "EiB", "ZiB", "YiB"];
	const i = Math.min(
		Math.floor(Math.log(bytes) / Math.log(k)),
		sizes.length - 1,
	);
	return `${Number.parseFloat((bytes / k ** i).toFixed(dm))} ${sizes[i]}`;
}

export function formatSpeed(bytesPerSec: number, decimals = 2) {
	if (getRuntimeConfig().speed_unit === "bits") {
		const bits = (bytesPerSec || 0) * 8;
		if (!bits) return "0 bps";
		const k = 1000;
		const dm = decimals < 0 ? 0 : decimals;
		const sizes = ["bps", "Kbps", "Mbps", "Gbps", "Tbps"];
		const i = Math.min(
			Math.floor(Math.log(bits) / Math.log(k)),
			sizes.length - 1,
		);
		return `${Number.parseFloat((bits / k ** i).toFixed(dm))} ${sizes[i]}`;
	}
	return `${formatBytes(bytesPerSec || 0, decimals)}/s`;
}

export function formatRelativeTime(timestamp: number): string {
	const now = Date.now();
	const diff = now - timestamp;
	const hours = Math.floor(diff / (1000 * 60 * 60));
	const minutes = Math.floor((diff % (1000 * 60 * 60)) / (1000 * 60));
	const seconds = Math.floor((diff % (1000 * 60)) / 1000);
	if (hours > 24) {
		const days = Math.floor(hours / 24);
		return `${days}d`;
	}
	if (hours > 0) return `${hours}h`;
	if (minutes > 0) return `${minutes}m`;
	if (seconds >= 0) return `${seconds}s`;
	return "0s";
}

export function formatTime(timestamp: number): string {
	const date = new Date(timestamp);
	const year = date.getFullYear();
	const month = date.getMonth() + 1;
	const day = date.getDate();
	const hours = date.getHours().toString().padStart(2, "0");
	const minutes = date.getMinutes().toString().padStart(2, "0");
	const seconds = date.getSeconds().toString().padStart(2, "0");
	return `${year}-${month}-${day} ${hours}:${minutes}:${seconds}`;
}

export function formatTime12(timestamp: number): string {
	const date = new Date(timestamp);
	const hours = date.getHours();
	const minutes = date.getMinutes();
	const ampm = hours >= 12 ? "PM" : "AM";
	const hours12 = hours % 12 || 12;
	return `${hours12}:${minutes.toString().padStart(2, "0")} ${ampm}`;
}

const EMOJI_TO_COUNTRY_CODE: Record<string, string> = {
	"🇭🇰": "HK",
	"🇨🇳": "CN",
	"🇯🇵": "JP",
	"🇸🇬": "SG",
	"🇩🇪": "DE",
	"🇳🇱": "NL",
	"🇺🇸": "US",
	"🇬🇧": "GB",
	"🇫🇷": "FR",
	"🇰🇷": "KR",
	"🇦🇺": "AU",
	"🇨🇦": "CA",
	"🇧🇷": "BR",
	"🇮🇳": "IN",
	"🇷🇺": "RU",
	"🇮🇹": "IT",
	"🇪🇸": "ES",
	"🇹🇼": "TW",
	"🇲🇴": "MO",
	"🇹🇭": "TH",
	"🇲🇾": "MY",
	"🇻🇳": "VN",
	"🇵🇭": "PH",
	"🇮🇩": "ID",
	"🇳🇴": "NO",
	"🇸🇪": "SE",
	"🇫🇮": "FI",
	"🇩🇰": "DK",
	"🇨🇭": "CH",
	"🇦🇹": "AT",
	"🇧🇪": "BE",
	"🇮🇪": "IE",
	"🇵🇹": "PT",
	"🇵🇱": "PL",
	"🇨🇿": "CZ",
	"🇭🇺": "HU",
	"🇬🇷": "GR",
	"🇹🇷": "TR",
	"🇺🇦": "UA",
	"🇷🇴": "RO",
	"🇧🇬": "BG",
	"🇭🇷": "HR",
	"🇸🇮": "SI",
	"🇸🇰": "SK",
	"🇱🇹": "LT",
	"🇱🇻": "LV",
	"🇪🇪": "EE",
	"🇮🇸": "IS",
	"🇱🇺": "LU",
	"🇲🇹": "MT",
	"🇨🇾": "CY",
};

export function isEmojiFlag(str: string): boolean {
	const flagEmojiRegex = /[\u{1F1E6}-\u{1F1FF}]{2}/u;
	return flagEmojiRegex.test(str);
}

export function convertEmojiToCountryCode(emoji: string): string | null {
	if (!isEmojiFlag(emoji)) return emoji.toUpperCase();
	return EMOJI_TO_COUNTRY_CODE[emoji] || null;
}

export function getCountryCodeForMap(countryIdentifier: string): string | null {
	if (!countryIdentifier) return null;
	if (isEmojiFlag(countryIdentifier)) {
		return EMOJI_TO_COUNTRY_CODE[countryIdentifier] || null;
	}
	return countryIdentifier.toUpperCase();
}
