// 主题与样式页：集中管理 Logo、链接、字体、主题色、刷新间隔、前台显示开关及自定义 CSS/前端 HTML，修改后自动保存
// Theme & style page: manages logo, links, font, theme color, fetch interval, display switches, and custom CSS/frontend HTML with auto-save

import { Loader2 } from "lucide-react";
import { useCallback, useEffect, useRef, useState } from "react";
import { toast } from "sonner";
import {
	saveAdminSettings,
	saveAdminSettingsPatch,
} from "@/admin/api/settings";
import { Field } from "@/admin/components/field";
import { InfoTooltip } from "@/admin/components/info-tooltip";
import {
	SaveStatusIndicator,
	useSaveStatus,
} from "@/admin/components/save-status";
import { SettingsTab } from "@/admin/components/settings-tab";
import { Button } from "@/admin/components/ui/button";
import { Checkbox } from "@/admin/components/ui/checkbox";
import { Input } from "@/admin/components/ui/input";
import { Label } from "@/admin/components/ui/label";
import { Textarea } from "@/admin/components/ui/textarea";
import { useAdminSettings } from "@/admin/hooks/useSettings";
import { adminErrorMessage } from "@/admin/lib/errors";
import { useAdminTranslation } from "@/admin/lib/use-admin-translation";
import {
	type AdminLink,
	type AdminSettings,
	DEFAULT_ADMIN_SETTINGS,
} from "@/admin/types/admin";

interface ThemeStyleErrors {
	logo_url?: string;
	links?: string;
	font_family?: string;
	theme_color?: string;
	fetch_interval_ms?: string;
	custom_css?: string;
	custom_html?: string;
}

function isHttpUrl(value: string): boolean {
	try {
		const parsed = new URL(value);
		return parsed.protocol === "http:" || parsed.protocol === "https:";
	} catch {
		return false;
	}
}

function isSafeLogo(value: string): boolean {
	if (value.startsWith("/") && !value.startsWith("//")) return true;
	return isHttpUrl(value);
}

function isSafeFontFamily(value: string): boolean {
	return (
		value.length <= 128 &&
		(value.length === 0 || /^[A-Za-z0-9 ,_-]+$/.test(value))
	);
}

const AUTO_SAVE_DEBOUNCE_MS = 800;

export default function FrontendManagerPage() {
	const { t } = useAdminTranslation();
	const { settings, error, updateSettings } = useAdminSettings();
	const [form, setForm] = useState<AdminSettings>(settings);
	const [errors, setErrors] = useState<ThemeStyleErrors>({});
	const [generalError, setGeneralError] = useState<string | null>(null);
	const [savingCustom, setSavingCustom] = useState(false);
	const saveStatus = useSaveStatus();
	const debounceRef = useRef<ReturnType<typeof setTimeout> | null>(null);
	const inputVersionRef = useRef(0);
	const latestSavedVersionRef = useRef(0);
	const lastAutoSavedRef = useRef<AdminSettings | null>(null);

	useEffect(() => {
		// 自动保存回传的配置不再覆盖正在输入的表单，避免 trim 或在途请求吞字与吞空格
		// Do not overwrite the active form with auto-save responses so trimming or in-flight requests do not drop characters or spaces
		if (settings === lastAutoSavedRef.current) return;
		setForm(settings);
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

	const validate = useCallback(
		(candidate: AdminSettings): { valid: boolean; next: AdminSettings } => {
			const nextErrors: ThemeStyleErrors = {};
			const logoUrl = candidate.logo_url.trim();
			const fontFamily = candidate.font_family.trim();
			const themeColor = candidate.theme_color.trim();

			if (logoUrl.length > 0 && !isSafeLogo(logoUrl)) {
				nextErrors.logo_url = t("Admin.ValidationLogoUrl");
			}
			const links: AdminLink[] = [];
			for (const item of candidate.links) {
				const name = item.name.trim();
				const url = item.url.trim();
				if (!name && !url) continue;
				if (!name || !url || !isHttpUrl(url)) {
					nextErrors.links = t("Admin.ValidationLinks");
					break;
				}
				links.push({ name, url });
			}
			if (!isSafeFontFamily(fontFamily)) {
				nextErrors.font_family = t("Admin.ValidationFontFamily");
			}
			if (themeColor.length > 0 && !/^#[0-9a-fA-F]{6}$/.test(themeColor)) {
				nextErrors.theme_color = t("Admin.ValidationThemeColor");
			}
			const interval = Number(candidate.fetch_interval_ms);
			if (!Number.isInteger(interval) || interval < 1000 || interval > 60000) {
				nextErrors.fetch_interval_ms = t("Admin.ValidationFetchInterval");
			}
			setErrors(nextErrors);
			return {
				valid: Object.keys(nextErrors).length === 0,
				next: {
					...candidate,
					logo_url: logoUrl,
					links,
					font_family: fontFamily,
					theme_color: themeColor,
					fetch_interval_ms: interval,
				},
			};
		},
		[t],
	);

	const persist = useCallback(
		async (candidate: AdminSettings, version: number) => {
			setGeneralError(null);
			const { valid, next } = validate(candidate);
			if (!valid) {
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

	const scheduleSave = (candidate: AdminSettings, immediate = false) => {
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
	};

	const update = <K extends keyof AdminSettings>(
		key: K,
		value: AdminSettings[K],
		immediate = false,
	) => {
		const next = { ...form, [key]: value };
		setForm(next);
		scheduleSave(next, immediate);
	};

	const customDirty =
		form.custom_css !== settings.custom_css ||
		form.custom_html !== settings.custom_html;

	const handleSaveCustom = async () => {
		const nextErrors: ThemeStyleErrors = {};
		const encoder = new TextEncoder();
		if (encoder.encode(form.custom_css).length > 16_384) {
			nextErrors.custom_css = t("Admin.ValidationCustomCodeLength");
		}
		if (encoder.encode(form.custom_html).length > 16_384) {
			nextErrors.custom_html = t("Admin.ValidationCustomCodeLength");
		}
		setErrors((prev) => ({
			...prev,
			custom_css: nextErrors.custom_css,
			custom_html: nextErrors.custom_html,
		}));
		if (Object.keys(nextErrors).length > 0) return;
		setSavingCustom(true);
		saveStatus.markSaving();
		try {
			const saved = await saveAdminSettingsPatch(
				{
					custom_css: form.custom_css,
					custom_html: form.custom_html,
				},
				settings,
			);
			updateSettings(saved);
			saveStatus.markSaved();
		} catch (err) {
			saveStatus.markIdle();
			const message = adminErrorMessage(err);
			setGeneralError(message);
			toast.error(message);
		} finally {
			setSavingCustom(false);
		}
	};

	const updateLink = (index: number, patch: Partial<AdminLink>) => {
		const next: AdminSettings = {
			...form,
			links: form.links.map((item, position) =>
				position === index ? { ...item, ...patch } : item,
			),
		};
		setForm(next);
		scheduleSave(next, false);
	};

	const addLink = () => {
		setForm((current) => ({
			...current,
			links: [...current.links, { name: "", url: "" }],
		}));
	};

	const removeLink = (index: number) => {
		const next: AdminSettings = {
			...form,
			links: form.links.filter((_, position) => position !== index),
		};
		setForm(next);
		scheduleSave(next, true);
	};

	const checkRow = (
		key: keyof Pick<
			AdminSettings,
			| "show_flag"
			| "disable_cartoon"
			| "reduce_motion"
			| "show_tag"
			| "show_tag_count"
			| "show_net_transfer"
			| "force_use_svg_flag"
			| "fixed_top_server_name"
			| "disable_index"
			| "show_ip_info"
			| "show_server_detail_summary"
			| "show_online_periods"
			| "show_version"
		>,
		label: string,
		checked: boolean,
		hint: string,
	) => (
		<div className="flex items-start space-x-2" key={key}>
			<Checkbox
				className="mt-0.5"
				id={`setting-${key}`}
				data-testid={`admin-setting-${key}`}
				checked={checked}
				onCheckedChange={(value) => update(key, value === true, true)}
			/>
			<div className="grid gap-1 leading-none">
				<Label htmlFor={`setting-${key}`} className="text-sm">
					{label}
				</Label>
				<p className="text-muted-foreground text-xs leading-snug">{hint}</p>
			</div>
		</div>
	);

	return (
		<div className="px-3">
			<div className="mt-6 mb-4 flex items-center justify-between gap-3">
				<SettingsTab className="min-w-0 flex-1" />
				<SaveStatusIndicator status={saveStatus.status} />
			</div>
			<div className="space-y-6 my-2">
				<div className="space-y-3">
					<Field label={t("Admin.LogoURL")} error={errors.logo_url}>
						<Input
							data-testid="admin-setting-logo-url"
							placeholder={t("Admin.PlaceholderLogoUrl")}
							value={form.logo_url}
							onChange={(event) => update("logo_url", event.target.value)}
						/>
					</Field>
					<Field label={t("Admin.Links")} error={errors.links}>
						<div className="space-y-2">
							{form.links.map((link, index) => (
								<div key={index} className="flex flex-wrap items-center gap-2">
									<Input
										className="w-40"
										data-testid={`admin-setting-link-name-${index}`}
										placeholder={t("Admin.LinkName")}
										value={link.name}
										onChange={(event) =>
											updateLink(index, { name: event.target.value })
										}
									/>
									<Input
										className="min-w-48 flex-1"
										data-testid={`admin-setting-link-url-${index}`}
										placeholder={t("Admin.PlaceholderLinkUrl")}
										value={link.url}
										onChange={(event) =>
											updateLink(index, { url: event.target.value })
										}
									/>
									<Button
										type="button"
										variant="outline"
										size="sm"
										onClick={() => removeLink(index)}
									>
										{t("Admin.RemoveLink")}
									</Button>
								</div>
							))}
							<Button
								type="button"
								variant="outline"
								size="sm"
								data-testid="admin-setting-add-link"
								onClick={addLink}
							>
								{t("Admin.AddLink")}
							</Button>
						</div>
					</Field>
					<div className="grid grid-cols-1 gap-4 md:grid-cols-3">
						<Field label={t("Admin.FontFamily")} error={errors.font_family}>
							<Input
								data-testid="admin-setting-font-family"
								value={form.font_family}
								placeholder={DEFAULT_ADMIN_SETTINGS.font_family}
								onChange={(event) => update("font_family", event.target.value)}
							/>
						</Field>
						<Field label={t("Admin.ThemeColor")} error={errors.theme_color}>
							<Input
								data-testid="admin-setting-theme-color"
								placeholder="#2563eb"
								value={form.theme_color}
								onChange={(event) => update("theme_color", event.target.value)}
							/>
						</Field>
						<Field
							label={t("Admin.FetchInterval")}
							error={errors.fetch_interval_ms}
						>
							<Input
								data-testid="admin-setting-fetch-interval"
								type="number"
								min={1000}
								max={60000}
								placeholder={t("Admin.PlaceholderFetchInterval")}
								value={String(form.fetch_interval_ms)}
								onChange={(event) =>
									update("fetch_interval_ms", Number(event.target.value))
								}
							/>
						</Field>
					</div>
					<div
						className="grid grid-cols-1 gap-2.5 pt-1 sm:grid-cols-2 lg:grid-cols-3"
						data-testid="admin-setting-switches"
					>
						{checkRow(
							"show_flag",
							t("Admin.ShowFlag"),
							form.show_flag,
							t("Admin.ShowFlagHint"),
						)}
						{checkRow(
							"disable_cartoon",
							t("Admin.DisableCartoon"),
							form.disable_cartoon,
							t("Admin.DisableCartoonHint"),
						)}
						{checkRow(
							"reduce_motion",
							t("Admin.ReduceMotion"),
							form.reduce_motion,
							t("Admin.ReduceMotionHint"),
						)}
						{checkRow(
							"show_tag",
							t("Admin.ShowTag"),
							form.show_tag,
							t("Admin.ShowTagHint"),
						)}
						{checkRow(
							"show_tag_count",
							t("Admin.ShowTagCount"),
							form.show_tag_count,
							t("Admin.ShowTagCountHint"),
						)}
						{checkRow(
							"show_net_transfer",
							t("Admin.ShowNetTransfer"),
							form.show_net_transfer,
							t("Admin.ShowNetTransferHint"),
						)}
						{checkRow(
							"force_use_svg_flag",
							t("Admin.ForceUseSvgFlag"),
							form.force_use_svg_flag,
							t("Admin.ForceUseSvgFlagHint"),
						)}
						{checkRow(
							"fixed_top_server_name",
							t("Admin.FixedTopServerName"),
							form.fixed_top_server_name,
							t("Admin.FixedTopServerNameHint"),
						)}
						{checkRow(
							"disable_index",
							t("Admin.DisableIndex"),
							form.disable_index,
							t("Admin.DisableIndexHint"),
						)}
						{checkRow(
							"show_ip_info",
							t("Admin.ShowIpInfo"),
							form.show_ip_info,
							t("Admin.ShowIpInfoHint"),
						)}
						{checkRow(
							"show_server_detail_summary",
							t("Admin.ShowServerDetailSummary"),
							form.show_server_detail_summary,
							t("Admin.ShowServerDetailSummaryHint"),
						)}
						{checkRow(
							"show_online_periods",
							t("Admin.ShowOnlinePeriods"),
							form.show_online_periods,
							t("Admin.ShowOnlinePeriodsHint"),
						)}
						{checkRow(
							"show_version",
							t("Admin.ShowVersion"),
							form.show_version,
							t("Admin.ShowVersionHint"),
						)}
					</div>
					{generalError ? (
						<p
							role="alert"
							className="text-[0.8rem] font-medium text-destructive"
							data-testid="admin-settings-error"
						>
							{generalError}
						</p>
					) : null}
				</div>

				<div className="border-t pt-4 space-y-4">
					<div className="flex flex-wrap items-center justify-between gap-2">
						<div className="flex items-center gap-2">
							<h3 className="text-sm font-medium text-foreground">
								{t("Admin.CustomFrontend")}
							</h3>
							<InfoTooltip content={t("Admin.CustomFrontendHint")} />
						</div>
						<Button
							type="button"
							size="sm"
							variant={customDirty ? "default" : "outline"}
							disabled={!customDirty || savingCustom}
							data-testid="admin-setting-custom-save"
							onClick={() => void handleSaveCustom()}
						>
							{savingCustom ? (
								<Loader2 className="h-4 w-4 animate-spin" aria-hidden="true" />
							) : (
								t("Save")
							)}
						</Button>
					</div>
					<Field
						label={t("Admin.CustomCss")}
						description={t("Admin.CustomCssHint")}
						error={errors.custom_css}
						htmlFor="admin-setting-custom-css"
					>
						<Textarea
							id="admin-setting-custom-css"
							data-testid="admin-setting-custom-css"
							rows={6}
							className="resize-y font-mono text-xs"
							placeholder=":root { --radius: 0.75rem; }"
							value={form.custom_css}
							disabled={savingCustom}
							onChange={(event) => {
								setForm((prev) => ({
									...prev,
									custom_css: event.target.value,
								}));
								setErrors((prev) => ({ ...prev, custom_css: undefined }));
							}}
						/>
					</Field>
					<Field
						label={t("Admin.CustomHtml")}
						description={t("Admin.CustomHtmlHint")}
						error={errors.custom_html}
						htmlFor="admin-setting-custom-html"
					>
						<Textarea
							id="admin-setting-custom-html"
							data-testid="admin-setting-custom-html"
							rows={6}
							className="resize-y font-mono text-xs"
							placeholder="<!-- <footer>...</footer> -->"
							value={form.custom_html}
							disabled={savingCustom}
							onChange={(event) => {
								setForm((prev) => ({
									...prev,
									custom_html: event.target.value,
								}));
								setErrors((prev) => ({ ...prev, custom_html: undefined }));
							}}
						/>
					</Field>
				</div>
			</div>
		</div>
	);
}
