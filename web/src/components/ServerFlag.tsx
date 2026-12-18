// 移植并适配自 NezhaDash 的国家旗帜组件，按需加载旗帜样式资源
//
// Country flag component ported and adapted from NezhaDash loading flag assets on demand

import getUnicodeFlagIcon from "country-flag-icons/unicode";
import { useEffect, useState } from "react";
import { useRuntimeConfig } from "@/lib/runtime-config";
import { cn, isEmojiFlag } from "@/lib/utils";

// 国旗展示：优先系统 Emoji，标志不可用或配置要求 SVG 时按需加载 flag-icons 样式并改用对应的 CSS 类
// Flag display: prefer system emoji, and lazily load flag-icons styles with matching CSS classes when emoji flags are unavailable or SVG is configured
export default function ServerFlag({
	country_code,
	className,
}: {
	country_code: string;
	className?: string;
}) {
	const config = useRuntimeConfig();
	const useSvgFlag = config.force_use_svg_flag;
	const [supportsEmojiFlags, setSupportsEmojiFlags] = useState(
		() => !useSvgFlag,
	);

	useEffect(() => {
		if (useSvgFlag) {
			// 仅在配置强制 SVG 或画布检测失败时加载样式，避免首屏携带全部国旗资源
			// Load the stylesheet only when SVG is forced or canvas detection fails, keeping all flag assets off the initial screen
			void import("flag-icons/css/flag-icons.min.css");
			setSupportsEmojiFlags(false);
			return;
		}

		const checkEmojiSupport = () => {
			const canvas = document.createElement("canvas");
			const ctx = canvas.getContext("2d");
			const emojiFlag = "🇺🇸";
			if (!ctx) return;
			ctx.fillStyle = "#000";
			ctx.textBaseline = "top";
			ctx.font = "32px Arial";
			ctx.fillText(emojiFlag, 0, 0);

			const support = ctx.getImageData(16, 16, 1, 1).data[3] !== 0;
			setSupportsEmojiFlags(support);
			if (!support) void import("flag-icons/css/flag-icons.min.css");
		};

		checkEmojiSupport();
	}, [useSvgFlag]);

	if (!country_code) return null;

	if (isEmojiFlag(country_code)) {
		const normalizedEmoji = country_code === "🇹🇼" ? "🇨🇳" : country_code;
		return (
			<span className={cn("text-[12px] text-muted-foreground", className)}>
				{normalizedEmoji}
			</span>
		);
	}

	if (!/^[A-Za-z]{2}$/.test(country_code)) return null;

	// TW 地区码映射为 CN 旗帜
	// Map TW to the CN flag
	const rawUpper = country_code.toUpperCase();
	const normalizedUpper = rawUpper === "TW" ? "CN" : rawUpper;
	const normalizedLower = normalizedUpper.toLowerCase();

	return (
		<span className={cn("text-[12px] text-muted-foreground", className)}>
			{useSvgFlag || !supportsEmojiFlags ? (
				<span className={`fi fi-${normalizedLower}`} />
			) : (
				getUnicodeFlagIcon(normalizedUpper)
			)}
		</span>
	);
}
