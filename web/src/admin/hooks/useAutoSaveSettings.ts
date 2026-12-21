// 后台设置页通用自动保存 hook：封装防抖保存、并发请求版本号保护与外部配置同步（避免吞字）
// Shared auto-save hook for admin settings pages: encapsulates debounced saving, request versioning, and external sync without overwriting active input

import { useCallback, useEffect, useRef, useState } from "react";
import { toast } from "sonner";
import { saveAdminSettings } from "@/admin/api/settings";
import { useSaveStatus } from "@/admin/components/save-status";
import { useAdminSettings } from "@/admin/hooks/useSettings";
import { adminErrorMessage } from "@/admin/lib/errors";
import type { AdminSettings } from "@/admin/types/admin";

const AUTO_SAVE_DEBOUNCE_MS = 800;

export interface AutoSaveValidationResult<TErrors> {
	errors: TErrors;
	next: AdminSettings;
}

interface UseAutoSaveSettingsOptions<TErrors extends object> {
	validate: (candidate: AdminSettings) => AutoSaveValidationResult<TErrors>;
	onExternalSettingsChange?: (settings: AdminSettings) => void;
}

export function useAutoSaveSettings<TErrors extends object>({
	validate,
	onExternalSettingsChange,
}: UseAutoSaveSettingsOptions<TErrors>) {
	const { settings, error, updateSettings } = useAdminSettings();
	const [form, setForm] = useState<AdminSettings>(settings);
	const [errors, setErrors] = useState<TErrors>({} as TErrors);
	const [generalError, setGeneralError] = useState<string | null>(null);
	const saveStatus = useSaveStatus();
	const debounceRef = useRef<ReturnType<typeof setTimeout> | null>(null);
	const inputVersionRef = useRef(0);
	const latestSavedVersionRef = useRef(0);
	const lastAutoSavedRef = useRef<AdminSettings | null>(null);
	const onExternalChangeRef = useRef(onExternalSettingsChange);
	onExternalChangeRef.current = onExternalSettingsChange;

	useEffect(() => {
		// 自动保存回传的配置不再覆盖正在输入的表单，避免 trim 或在途请求吞字与吞空格
		// Do not overwrite the active form with auto-save responses so trimming or in-flight requests do not drop characters or spaces
		if (settings === lastAutoSavedRef.current) return;
		setForm(settings);
		onExternalChangeRef.current?.(settings);
	}, [settings]);

	useEffect(() => {
		if (error) {
			setGeneralError(adminErrorMessage(error));
		}
	}, [error]);

	useEffect(() => {
		return () => {
			if (debounceRef.current) clearTimeout(debounceRef.current);
		};
	}, []);

	const persist = useCallback(
		async (candidate: AdminSettings, version: number) => {
			setGeneralError(null);
			const { errors: nextErrors, next } = validate(candidate);
			setErrors(nextErrors);
			if (Object.keys(nextErrors).length > 0) {
				saveStatus.markIdle();
				return;
			}
			saveStatus.markSaving();
			try {
				const saved = await saveAdminSettings(next);
				if (version < latestSavedVersionRef.current) return;
				latestSavedVersionRef.current = version;
				lastAutoSavedRef.current = saved;
				updateSettings(saved);
				saveStatus.markSaved();
			} catch (err) {
				saveStatus.markIdle();
				const message = adminErrorMessage(err);
				setGeneralError(message);
				toast.error(message);
			}
		},
		[saveStatus, updateSettings, validate],
	);

	const scheduleSave = useCallback(
		(candidate: AdminSettings, immediate = false) => {
			inputVersionRef.current += 1;
			const version = inputVersionRef.current;
			if (debounceRef.current) clearTimeout(debounceRef.current);
			if (immediate) {
				void persist(candidate, version);
				return;
			}
			debounceRef.current = setTimeout(() => {
				void persist(candidate, version);
			}, AUTO_SAVE_DEBOUNCE_MS);
		},
		[persist],
	);

	const update = useCallback(
		<K extends keyof AdminSettings>(
			key: K,
			value: AdminSettings[K],
			immediate = false,
		) => {
			setForm((prev) => {
				const next = { ...prev, [key]: value };
				scheduleSave(next, immediate);
				return next;
			});
		},
		[scheduleSave],
	);

	return {
		settings,
		updateSettings,
		form,
		setForm,
		errors,
		setErrors,
		generalError,
		setGeneralError,
		saveStatus,
		scheduleSave,
		update,
	};
}
