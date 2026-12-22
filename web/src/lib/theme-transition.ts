// 主题切换动画辅助：未开启减轻动态效果时从切换按钮中心执行圆形扩散（View Transitions API），开启时禁用过渡实现无撕裂闪切
// Theme transition helper: runs a circular reveal from the toggle button center via the View Transitions API unless reduce-motion is enabled, in which case it snaps instantly without element desync

import { startTransition } from "react";
import { flushSync } from "react-dom";

let activeTransition: ViewTransition | null = null;
let activeAnimation: Animation | null = null;
let transitionSeq = 0;

function syncRootThemeClass(nextTheme: "light" | "dark") {
	const root = document.documentElement;
	root.classList.remove("light", "dark");
	root.classList.add(nextTheme);
}

function applyInstantSwitch(
	nextTheme: "light" | "dark",
	applyTheme: () => void,
) {
	const root = document.documentElement;
	root.classList.add("theme-switching");
	syncRootThemeClass(nextTheme);
	flushSync(() => {
		applyTheme();
	});
	// 强制同步重排，确保所有元素在同一帧应用新主题变量
	// Force synchronous reflow so every element picks up the new theme tokens in the same frame
	void root.offsetHeight;
	if (typeof requestAnimationFrame === "function") {
		requestAnimationFrame(() => {
			root.classList.remove("theme-switching");
		});
	} else {
		root.classList.remove("theme-switching");
	}
}

export function runThemeTransition(
	triggerEl: HTMLElement | null,
	reduceMotion: boolean,
	nextTheme: "light" | "dark",
	applyTheme: () => void,
) {
	if (typeof document === "undefined" || typeof window === "undefined") {
		applyTheme();
		return;
	}

	if (reduceMotion || typeof document.startViewTransition !== "function") {
		applyInstantSwitch(nextTheme, applyTheme);
		return;
	}

	if (activeTransition) {
		try {
			activeAnimation?.cancel();
			activeAnimation = null;
			activeTransition.skipTransition();
		} catch {
			// 过渡可能已经结束，忽略取消失败
			// The transition may already have ended; ignore cancel failures
		}
		activeTransition = null;
	}

	const mySeq = ++transitionSeq;
	let applied = false;
	const commitThemeState = () => {
		if (applied) return;
		applied = true;
		startTransition(() => {
			applyTheme();
		});
	};
	const rect = triggerEl?.getBoundingClientRect();
	const x = rect ? rect.left + rect.width / 2 : window.innerWidth / 2;
	const y = rect ? rect.top + rect.height / 2 : window.innerHeight / 2;
	const endRadius = Math.hypot(
		Math.max(x, window.innerWidth - x),
		Math.max(y, window.innerHeight - y),
	);

	const root = document.documentElement;
	const isShrinking = nextTheme === "dark";
	if (isShrinking) {
		root.classList.add("theme-shrink");
	} else {
		root.classList.remove("theme-shrink");
	}
	const transition = document.startViewTransition(() => {
		// 捕获新快照时仅切换 html 类名（CSS 变量与 dark: 立即生效），把 React 状态同步移出关键捕获帧
		// Flip only the html class during snapshot capture (CSS vars and dark: apply immediately), keeping React re-renders off the capture frame
		root.classList.add("theme-switching");
		syncRootThemeClass(nextTheme);
	});
	activeTransition = transition;

	void transition.ready
		.then(() => {
			if (mySeq !== transitionSeq) return;
			commitThemeState();
			if (typeof root.animate === "function") {
				const clipPath = isShrinking
					? [
							`circle(${endRadius}px at ${x}px ${y}px)`,
							`circle(0px at ${x}px ${y}px)`,
						]
					: [
							`circle(0px at ${x}px ${y}px)`,
							`circle(${endRadius}px at ${x}px ${y}px)`,
						];
				activeAnimation = root.animate(
					{ clipPath },
					{
						duration: 500,
						easing: "cubic-bezier(0.76, 0, 0.24, 1)",
						fill: "forwards",
						pseudoElement: isShrinking
							? "::view-transition-old(root)"
							: "::view-transition-new(root)",
					},
				);
			}
		})
		.catch(() => {});

	void transition.finished.finally(() => {
		if (mySeq !== transitionSeq) return;
		// 确保即便 ready 未触发，主题状态也会落盘同步
		// Ensure theme state is always applied even if transition.ready was skipped
		commitThemeState();
		activeAnimation?.cancel();
		activeAnimation = null;
		activeTransition = null;
		root.classList.remove("theme-switching", "theme-shrink");
	});
}
