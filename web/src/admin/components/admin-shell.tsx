// 管理后台根布局：页头、居中内容区、页脚与通知，等待会话探测完成后再渲染
// Admin root layout: header, centered content, footer and toasts; render after the session probe finishes

import {
	type PointerEvent as ReactPointerEvent,
	useEffect,
	useState,
} from "react";
import { Outlet } from "react-router-dom";
import { useAuth } from "@/admin/hooks/useAuth";
import { useAdminSettings } from "@/admin/hooks/useSettings";
import { applyAdminLanguage } from "@/admin/lib/i18n";
import Header from "./header";
import { Toaster } from "./ui/sonner";

const ADMIN_WIDTH_STORAGE_KEY = "lanx_admin_content_width";
const DEFAULT_ADMIN_WIDTH = 1024;
const MIN_ADMIN_WIDTH = 768;

function loadStoredWidth(): number {
	try {
		const raw = localStorage.getItem(ADMIN_WIDTH_STORAGE_KEY);
		const parsed = raw ? Number(raw) : Number.NaN;
		if (Number.isFinite(parsed) && parsed >= MIN_ADMIN_WIDTH) {
			return parsed;
		}
	} catch {
		// 存储访问失败时回退默认宽度
		// Fall back to the default width when storage access fails
	}
	return DEFAULT_ADMIN_WIDTH;
}

export default function AdminShell() {
	const { profile, loading } = useAuth();
	const { settings } = useAdminSettings();
	const [contentWidth, setContentWidth] = useState<number>(loadStoredWidth);

	useEffect(() => {
		document.title = settings.site_title || "Lanx";
	}, [settings.site_title]);

	// 本地没有语言记录时使用站点默认语言；已有记录时以共享存储为准
	// Use the site default language when no local record exists; otherwise the shared storage wins
	useEffect(() => {
		let stored: string | null = null;
		try {
			stored = localStorage.getItem("language");
		} catch {
			stored = null;
		}
		if (!stored) applyAdminLanguage(settings.default_locale, false);
	}, [settings.default_locale]);

	if (loading || !profile) return null;

	const startSymmetricalResize = (
		side: "left" | "right",
		event: ReactPointerEvent<HTMLDivElement>,
	) => {
		event.preventDefault();
		const startX = event.clientX;
		const startWidth = contentWidth;
		const maxAllowed = Math.max(MIN_ADMIN_WIDTH, window.innerWidth - 32);

		const onMove = (moveEvent: PointerEvent) => {
			const delta =
				side === "right"
					? moveEvent.clientX - startX
					: startX - moveEvent.clientX;
			const next = Math.round(
				Math.min(maxAllowed, Math.max(MIN_ADMIN_WIDTH, startWidth + delta * 2)),
			);
			setContentWidth(next);
			try {
				localStorage.setItem(ADMIN_WIDTH_STORAGE_KEY, String(next));
			} catch {
				// 存储写入失败时忽略，宽度仍保留在组件状态中
				// Ignore storage write failures; the width stays in component state
			}
		};

		const onUp = () => {
			window.removeEventListener("pointermove", onMove);
			window.removeEventListener("pointerup", onUp);
		};

		window.addEventListener("pointermove", onMove);
		window.addEventListener("pointerup", onUp);
	};

	const resetWidth = () => {
		setContentWidth(DEFAULT_ADMIN_WIDTH);
		try {
			localStorage.removeItem(ADMIN_WIDTH_STORAGE_KEY);
		} catch {
			// 存储清除失败时忽略，仅重置组件内的宽度
			// Ignore storage removal failures; only the component width is reset
		}
	};

	return (
		<>
			<section
				className="text-sm mx-auto min-h-screen flex flex-col justify-between bg-background"
				style={
					{
						"--admin-content-width": `${contentWidth}px`,
					} as React.CSSProperties
				}
			>
				<div>
					<Header />
					<div
						className="relative mx-auto w-full"
						style={{ maxWidth: "var(--admin-content-width, 1024px)" }}
					>
						<div
							aria-hidden
							onPointerDown={(event) => startSymmetricalResize("left", event)}
							onDoubleClick={resetWidth}
							className="fixed-none absolute inset-y-0 -left-2 z-10 hidden w-3 cursor-ew-resize items-center justify-center opacity-0 transition-opacity hover:opacity-100 lg:flex"
						>
							<span className="h-12 w-1 rounded-full bg-border" />
						</div>
						<div
							aria-hidden
							onPointerDown={(event) => startSymmetricalResize("right", event)}
							onDoubleClick={resetWidth}
							className="fixed-none absolute inset-y-0 -right-2 z-10 hidden w-3 cursor-ew-resize items-center justify-center opacity-0 transition-opacity hover:opacity-100 lg:flex"
						>
							<span className="h-12 w-1 rounded-full bg-border" />
						</div>
						<Outlet />
					</div>
				</div>
			</section>
			<Toaster />
		</>
	);
}
