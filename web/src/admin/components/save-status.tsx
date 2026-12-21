// 行内保存状态指示器与状态钩子：用轻量的转圈/对勾提示替代右下角保存成功弹窗
// Inline save status indicator and hook: replace bottom-right save success toasts with compact spinner and check feedback

import { Check, Loader2 } from "lucide-react";
import { useCallback, useEffect, useRef, useState } from "react";
import { useAdminTranslation } from "@/admin/lib/use-admin-translation";

export type SaveStatus = "idle" | "saving" | "saved";

const SAVED_VISIBLE_MS = 2500;

export function useSaveStatus() {
	const [status, setStatus] = useState<SaveStatus>("idle");
	const timerRef = useRef<ReturnType<typeof setTimeout> | null>(null);

	const clearTimer = useCallback(() => {
		if (timerRef.current) {
			clearTimeout(timerRef.current);
			timerRef.current = null;
		}
	}, []);

	useEffect(() => clearTimer, [clearTimer]);

	const markSaving = useCallback(() => {
		clearTimer();
		setStatus("saving");
	}, [clearTimer]);

	const markSaved = useCallback(() => {
		clearTimer();
		setStatus("saved");
		timerRef.current = setTimeout(() => {
			setStatus("idle");
			timerRef.current = null;
		}, SAVED_VISIBLE_MS);
	}, [clearTimer]);

	const markIdle = useCallback(() => {
		clearTimer();
		setStatus("idle");
	}, [clearTimer]);

	return { status, markSaving, markSaved, markIdle };
}

export function SaveStatusIndicator({ status }: { status: SaveStatus }) {
	const { t } = useAdminTranslation();
	if (status === "idle") {
		return <span className="h-5" aria-hidden="true" />;
	}
	return (
		<span
			role="status"
			aria-live="polite"
			data-testid="admin-save-status"
			className="inline-flex h-5 items-center gap-1.5 text-xs font-medium text-muted-foreground"
		>
			{status === "saving" ? (
				<>
					<Loader2 className="h-3.5 w-3.5 animate-spin" aria-hidden="true" />
					<span>{t("Admin.Saving")}</span>
				</>
			) : (
				<>
					<Check
						className="h-3.5 w-3.5 text-emerald-500 dark:text-emerald-400"
						aria-hidden="true"
					/>
					<span className="text-emerald-600 dark:text-emerald-400">
						{t("Admin.Saved")}
					</span>
				</>
			)}
		</span>
	);
}
