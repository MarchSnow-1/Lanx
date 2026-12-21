// 系统设置页：管理站点标题、描述、单位制与 Agent 上报渠道地址，修改后自动保存
// Settings page: manages site title, description, display units, and agent report channel addresses with auto-save

import {
	AlertTriangle,
	ArrowDown,
	ArrowUp,
	Loader2,
	Plus,
	RotateCw,
	Trash2,
	X,
} from "lucide-react";
import { useCallback, useEffect, useRef, useState } from "react";
import { toast } from "sonner";
import {
	restartServer,
	saveAdminSettings,
	saveAdminSettingsPatch,
} from "@/admin/api/settings";
import { Field } from "@/admin/components/field";
import { InfoTooltip } from "@/admin/components/info-tooltip";
import { ReportChannelSchemePicker } from "@/admin/components/report-channel-scheme-select";
import {
	SaveStatusIndicator,
	useSaveStatus,
} from "@/admin/components/save-status";
import { SettingsTab } from "@/admin/components/settings-tab";
import { Button } from "@/admin/components/ui/button";
import {
	Dialog,
	DialogContent,
	DialogDescription,
	DialogFooter,
	DialogHeader,
	DialogTitle,
} from "@/admin/components/ui/dialog";
import { Input } from "@/admin/components/ui/input";
import {
	Select,
	SelectContent,
	SelectItem,
	SelectTrigger,
	SelectValue,
} from "@/admin/components/ui/select";
import { Textarea } from "@/admin/components/ui/textarea";
import { useAdminSettings } from "@/admin/hooks/useSettings";
import { adminErrorMessage } from "@/admin/lib/errors";
import {
	isValidReportChannelUrl,
	MAX_REPORT_CHANNELS,
	resolveReportChannels,
} from "@/admin/lib/report-channels";
import { useAdminTranslation } from "@/admin/lib/use-admin-translation";
import type { AdminSettings } from "@/admin/types/admin";

interface SettingsErrors {
	site_title?: string;
	site_description?: string;
	report_http_url?: string;
	report_ws_url?: string;
	report_tcp_url?: string;
	report_channels?: string;
	web_listen?: string;
	web_tls_cert?: string;
	web_tls_key?: string;
	http_tls_cert?: string;
	http_tls_key?: string;
	ws_tls_cert?: string;
	ws_tls_key?: string;
	tls_reload_interval_seconds?: string;
	http_listen?: string;
	ws_listen?: string;
	tcp_listen?: string;
	offline_after_seconds?: string;
}

function isUrlWithProtocols(value: string, protocols: string[]): boolean {
	try {
		const parsed = new URL(value);
		return protocols.includes(parsed.protocol);
	} catch {
		return false;
	}
}

function isSocketAddr(value: string): boolean {
	const trimmed = value.trim();
	if (trimmed === "") return true;
	const match = /^(?:\[([^\]]+)\]|(\d{1,3}(?:\.\d{1,3}){3})):(\d{1,5})$/.exec(
		trimmed,
	);
	if (!match) return false;
	const port = Number(match[3]);
	if (!Number.isInteger(port) || port < 1 || port > 65535) return false;
	if (match[2]) {
		return match[2].split(".").every((octet) => {
			const n = Number(octet);
			return Number.isInteger(n) && n >= 0 && n <= 255;
		});
	}
	return Boolean(match[1]?.includes(":"));
}

const AUTO_SAVE_DEBOUNCE_MS = 800;

export default function SettingsPage() {
	const { t } = useAdminTranslation();
	const { settings, error, updateSettings } = useAdminSettings();
	const [form, setForm] = useState<AdminSettings>(settings);
	const [errors, setErrors] = useState<SettingsErrors>({});
	const [generalError, setGeneralError] = useState<string | null>(null);
	const [savingWebListen, setSavingWebListen] = useState(false);
	const [savingReportListeners, setSavingReportListeners] = useState(false);
	const [restartOpen, setRestartOpen] = useState(false);
	const [restarting, setRestarting] = useState(false);
	const [channelList, setChannelList] = useState<string[]>(() =>
		resolveReportChannels(settings),
	);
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
		setChannelList(resolveReportChannels(settings));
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
			const nextErrors: SettingsErrors = {};
			const title = candidate.site_title.trim();
			const description = candidate.site_description.trim();
			const reportHttpUrl = candidate.report_http_url.trim();
			const reportWsUrl = candidate.report_ws_url.trim();
			const reportTcpUrl = candidate.report_tcp_url.trim();
			const normalizedChannels = candidate.report_channels
				.map((item) => item.trim())
				.filter((item) => item.length > 0);
			const webListen = candidate.web_listen.trim();
			const httpListen = candidate.http_listen.trim();
			const wsListen = candidate.ws_listen.trim();
			const tcpListen = candidate.tcp_listen.trim();

			if (title.length > 128) {
				nextErrors.site_title = t("Admin.ValidationMaxLength", { max: 128 });
			}
			if (description.length > 256) {
				nextErrors.site_description = t("Admin.ValidationMaxLength", {
					max: 256,
				});
			}
			if (
				reportHttpUrl.length > 0 &&
				(reportHttpUrl.length > 256 ||
					!isUrlWithProtocols(reportHttpUrl, ["http:", "https:"]))
			) {
				nextErrors.report_http_url = t("Admin.ValidationReportHttpUrl");
			}
			if (
				reportWsUrl.length > 0 &&
				(reportWsUrl.length > 256 ||
					!isUrlWithProtocols(reportWsUrl, ["ws:", "wss:"]))
			) {
				nextErrors.report_ws_url = t("Admin.ValidationReportWsUrl");
			}
			if (
				reportTcpUrl.length > 0 &&
				(reportTcpUrl.length > 256 ||
					!isUrlWithProtocols(reportTcpUrl, ["tcp:"]))
			) {
				nextErrors.report_tcp_url = t("Admin.ValidationReportTcpUrl");
			}
			if (
				normalizedChannels.length > MAX_REPORT_CHANNELS ||
				normalizedChannels.some((url) => !isValidReportChannelUrl(url))
			) {
				nextErrors.report_channels = t("Admin.ValidationReportChannelUrl");
			}
			if (webListen.length > 0 && !isSocketAddr(webListen)) {
				nextErrors.web_listen = t("Admin.ValidationSocketAddr");
			}
			if (httpListen.length > 0 && !isSocketAddr(httpListen)) {
				nextErrors.http_listen = t("Admin.ValidationSocketAddr");
			}
			if (wsListen.length > 0 && !isSocketAddr(wsListen)) {
				nextErrors.ws_listen = t("Admin.ValidationSocketAddr");
			}
			if (tcpListen.length > 0 && !isSocketAddr(tcpListen)) {
				nextErrors.tcp_listen = t("Admin.ValidationSocketAddr");
			}
			const offlineAfter = Math.round(Number(candidate.offline_after_seconds));
			if (
				!Number.isFinite(offlineAfter) ||
				offlineAfter < 5 ||
				offlineAfter > 3600
			) {
				nextErrors.offline_after_seconds = t(
					"Admin.ValidationOfflineAfterSeconds",
				);
			}
			setErrors(nextErrors);
			return {
				valid: Object.keys(nextErrors).length === 0,
				next: {
					...candidate,
					site_title: title,
					site_description: description,
					report_http_url: reportHttpUrl,
					report_ws_url: reportWsUrl,
					report_tcp_url: reportTcpUrl,
					report_channels: normalizedChannels,
					web_listen: webListen,
					http_listen: httpListen,
					ws_listen: wsListen,
					tcp_listen: tcpListen,
					offline_after_seconds: offlineAfter,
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

	const webServiceDirty =
		form.web_listen.trim() !== settings.web_listen.trim() ||
		form.web_tls_cert.trim() !== settings.web_tls_cert.trim() ||
		form.web_tls_key.trim() !== settings.web_tls_key.trim();
	const reportListenersDirty =
		form.http_listen.trim() !== settings.http_listen.trim() ||
		form.ws_listen.trim() !== settings.ws_listen.trim() ||
		form.tcp_listen.trim() !== settings.tcp_listen.trim() ||
		form.http_tls_cert.trim() !== settings.http_tls_cert.trim() ||
		form.http_tls_key.trim() !== settings.http_tls_key.trim() ||
		form.ws_tls_cert.trim() !== settings.ws_tls_cert.trim() ||
		form.ws_tls_key.trim() !== settings.ws_tls_key.trim() ||
		Number(form.tls_reload_interval_seconds) !==
			Number(settings.tls_reload_interval_seconds);

	const handleSaveWebService = async () => {
		const value = form.web_listen.trim();
		const cert = form.web_tls_cert.trim();
		const key = form.web_tls_key.trim();
		const nextErrors: SettingsErrors = {};
		if (value.length > 0 && !isSocketAddr(value)) {
			nextErrors.web_listen = t("Admin.ValidationSocketAddr");
		}
		if ((cert.length === 0) !== (key.length === 0)) {
			const pairError = t("Admin.Error.webTlsPairRequired");
			nextErrors.web_tls_cert = pairError;
			nextErrors.web_tls_key = pairError;
		}
		setErrors((prev) => ({
			...prev,
			web_listen: nextErrors.web_listen,
			web_tls_cert: nextErrors.web_tls_cert,
			web_tls_key: nextErrors.web_tls_key,
		}));
		if (Object.keys(nextErrors).length > 0) return;
		setSavingWebListen(true);
		saveStatus.markSaving();
		try {
			const saved = await saveAdminSettingsPatch(
				{
					web_listen: value,
					web_tls_cert: cert,
					web_tls_key: key,
				},
				settings,
			);
			updateSettings(saved);
			saveStatus.markSaved();
		} catch (err) {
			saveStatus.markIdle();
			const message = adminErrorMessage(err);
			setErrors((prev) => ({ ...prev, web_listen: message }));
			toast.error(message);
		} finally {
			setSavingWebListen(false);
		}
	};

	const handleConfirmRestart = async () => {
		if (restarting) return;
		setRestarting(true);
		try {
			await restartServer();
			toast.success(t("Admin.RestartRequested"));
			setRestartOpen(false);
		} catch (err) {
			toast.error(adminErrorMessage(err));
		} finally {
			setRestarting(false);
		}
	};

	const handleSaveReportListeners = async () => {
		const httpListen = form.http_listen.trim();
		const wsListen = form.ws_listen.trim();
		const tcpListen = form.tcp_listen.trim();
		const httpTlsCert = form.http_tls_cert.trim();
		const httpTlsKey = form.http_tls_key.trim();
		const wsTlsCert = form.ws_tls_cert.trim();
		const wsTlsKey = form.ws_tls_key.trim();
		const reloadInterval = Math.round(Number(form.tls_reload_interval_seconds));
		const nextErrors: SettingsErrors = {};
		if (httpListen.length > 0 && !isSocketAddr(httpListen)) {
			nextErrors.http_listen = t("Admin.ValidationSocketAddr");
		}
		if (wsListen.length > 0 && !isSocketAddr(wsListen)) {
			nextErrors.ws_listen = t("Admin.ValidationSocketAddr");
		}
		if (tcpListen.length > 0 && !isSocketAddr(tcpListen)) {
			nextErrors.tcp_listen = t("Admin.ValidationSocketAddr");
		}
		if (httpTlsCert.length > 0 !== httpTlsKey.length > 0) {
			const pairError = t("Admin.Error.webTlsPairRequired");
			nextErrors.http_tls_cert = pairError;
			nextErrors.http_tls_key = pairError;
		}
		if (wsTlsCert.length > 0 !== wsTlsKey.length > 0) {
			const pairError = t("Admin.Error.webTlsPairRequired");
			nextErrors.ws_tls_cert = pairError;
			nextErrors.ws_tls_key = pairError;
		}
		if (
			!Number.isInteger(reloadInterval) ||
			reloadInterval < 10 ||
			reloadInterval > 86_400
		) {
			nextErrors.tls_reload_interval_seconds = t(
				"Admin.ValidationTlsReloadInterval",
			);
		}
		setErrors((prev) => ({
			...prev,
			http_listen: nextErrors.http_listen,
			ws_listen: nextErrors.ws_listen,
			tcp_listen: nextErrors.tcp_listen,
			http_tls_cert: nextErrors.http_tls_cert,
			http_tls_key: nextErrors.http_tls_key,
			ws_tls_cert: nextErrors.ws_tls_cert,
			ws_tls_key: nextErrors.ws_tls_key,
			tls_reload_interval_seconds: nextErrors.tls_reload_interval_seconds,
		}));
		if (Object.keys(nextErrors).length > 0) return;
		setSavingReportListeners(true);
		saveStatus.markSaving();
		try {
			const saved = await saveAdminSettingsPatch(
				{
					http_listen: httpListen,
					ws_listen: wsListen,
					tcp_listen: tcpListen,
					http_tls_cert: httpTlsCert,
					http_tls_key: httpTlsKey,
					ws_tls_cert: wsTlsCert,
					ws_tls_key: wsTlsKey,
					tls_reload_interval_seconds: reloadInterval,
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
			setSavingReportListeners(false);
		}
	};

	const reportListenerRows = [
		{
			key: "http_listen" as const,
			badge: "HTTP",
			label: t("Admin.HttpListenAddress"),
			placeholder: "127.0.0.1:9529",
			testId: "admin-setting-http-listen",
			active: settings.http_listen.trim().length > 0,
		},
		{
			key: "ws_listen" as const,
			badge: "WS",
			label: t("Admin.WsListenAddress"),
			placeholder: "127.0.0.1:9530",
			testId: "admin-setting-ws-listen",
			active: settings.ws_listen.trim().length > 0,
		},
		{
			key: "tcp_listen" as const,
			badge: "TCP",
			label: t("Admin.TcpListenAddress"),
			placeholder: "127.0.0.1:9531",
			testId: "admin-setting-tcp-listen",
			active: settings.tcp_listen.trim().length > 0,
		},
	];

	const commitChannelList = (nextList: string[], immediate = false) => {
		setChannelList(nextList);
		const normalized = nextList
			.map((item) => item.trim())
			.filter((item) => item.length > 0);
		const nextForm = { ...form, report_channels: normalized };
		setForm(nextForm);
		scheduleSave(nextForm, immediate);
	};

	const addChannel = () => {
		if (channelList.length >= MAX_REPORT_CHANNELS) return;
		setChannelList((current) => [...current, ""]);
	};

	const updateChannel = (index: number, value: string) => {
		const nextList = channelList.map((item, idx) =>
			idx === index ? value : item,
		);
		commitChannelList(nextList, false);
	};

	const moveChannel = (index: number, delta: -1 | 1) => {
		const target = index + delta;
		if (target < 0 || target >= channelList.length) return;
		const nextList = [...channelList];
		const [moved] = nextList.splice(index, 1);
		nextList.splice(target, 0, moved);
		commitChannelList(nextList, true);
	};

	const removeChannel = (index: number) => {
		const nextList = channelList.filter((_, idx) => idx !== index);
		commitChannelList(nextList, true);
	};

	return (
		<div className="px-3">
			<div className="mt-6 mb-4 flex items-center justify-between gap-3">
				<SettingsTab className="min-w-0 flex-1" />
				<SaveStatusIndicator status={saveStatus.status} />
			</div>
			<div className="space-y-4 my-2">
				<Field label={t("SiteName")} error={errors.site_title}>
					<Input
						data-testid="admin-setting-site-title"
						value={form.site_title}
						onChange={(event) => update("site_title", event.target.value)}
					/>
				</Field>
				<Field
					label={t("Admin.SiteDescription")}
					error={errors.site_description}
				>
					<Textarea
						className="resize-y"
						data-testid="admin-setting-site-description"
						value={form.site_description}
						onChange={(event) => update("site_description", event.target.value)}
					/>
				</Field>
				<div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
					<Field label={t("Admin.SizeUnit")}>
						<Select
							value={form.size_unit}
							onValueChange={(value) =>
								update(
									"size_unit",
									value === "decimal" ? "decimal" : "binary",
									true,
								)
							}
						>
							<SelectTrigger data-testid="admin-setting-size-unit">
								<SelectValue />
							</SelectTrigger>
							<SelectContent>
								<SelectItem value="binary">
									{t("Admin.SizeUnitBinary")}
								</SelectItem>
								<SelectItem value="decimal">
									{t("Admin.SizeUnitDecimal")}
								</SelectItem>
							</SelectContent>
						</Select>
					</Field>
					<Field label={t("Admin.SpeedUnit")}>
						<Select
							value={form.speed_unit}
							onValueChange={(value) =>
								update("speed_unit", value === "bits" ? "bits" : "bytes", true)
							}
						>
							<SelectTrigger data-testid="admin-setting-speed-unit">
								<SelectValue />
							</SelectTrigger>
							<SelectContent>
								<SelectItem value="bytes">
									{t("Admin.SpeedUnitBytes")}
								</SelectItem>
								<SelectItem value="bits">{t("Admin.SpeedUnitBits")}</SelectItem>
							</SelectContent>
						</Select>
					</Field>
				</div>
				<Field
					label={t("Admin.OfflineAfterSeconds")}
					description={t("Admin.OfflineAfterSecondsHint")}
					error={errors.offline_after_seconds}
				>
					<Input
						data-testid="admin-setting-offline-after-seconds"
						type="number"
						min={5}
						max={3600}
						value={String(form.offline_after_seconds)}
						onChange={(event) =>
							update("offline_after_seconds", Number(event.target.value))
						}
					/>
				</Field>
				<div
					className="border-t pt-4 space-y-4"
					data-testid="admin-setting-listen-addresses"
				>
					<div className="flex flex-wrap items-center justify-between gap-2">
						<div className="flex items-center gap-2">
							<h3 className="text-sm font-medium text-foreground">
								{t("Admin.WebService")}
							</h3>
							<span className="text-xs text-muted-foreground">
								{t("Admin.RequiresRestart")}
							</span>
							<InfoTooltip content={t("Admin.WebServiceHint")} />
						</div>
						<div className="flex items-center gap-2">
							<Button
								type="button"
								size="sm"
								variant="outline"
								className="gap-1.5"
								data-testid="admin-server-restart-button"
								onClick={() => setRestartOpen(true)}
							>
								<RotateCw className="h-3.5 w-3.5" aria-hidden="true" />
								{t("Admin.RestartServer")}
							</Button>
							<Button
								type="button"
								size="sm"
								variant={webServiceDirty ? "default" : "outline"}
								disabled={!webServiceDirty || savingWebListen}
								data-testid="admin-setting-web-listen-save"
								onClick={() => void handleSaveWebService()}
							>
								{savingWebListen ? (
									<Loader2
										className="h-4 w-4 animate-spin"
										aria-hidden="true"
									/>
								) : (
									t("Save")
								)}
							</Button>
						</div>
					</div>
					<Field
						label={t("Admin.WebListenAddress")}
						description={t("Admin.ListenAddressesHint")}
						error={errors.web_listen}
						htmlFor="admin-setting-web-listen"
					>
						<Input
							id="admin-setting-web-listen"
							data-testid="admin-setting-web-listen"
							placeholder="127.0.0.1:9528"
							value={form.web_listen}
							disabled={savingWebListen}
							onChange={(event) => {
								setForm((prev) => ({
									...prev,
									web_listen: event.target.value,
								}));
								setErrors((prev) => ({ ...prev, web_listen: undefined }));
							}}
						/>
					</Field>
					<div className="grid grid-cols-1 gap-4 md:grid-cols-2">
						<Field
							label={t("Admin.WebTlsCert")}
							description={t("Admin.WebTlsHint")}
							error={errors.web_tls_cert}
							htmlFor="admin-setting-web-tls-cert"
						>
							<div className="relative">
								<Input
									id="admin-setting-web-tls-cert"
									data-testid="admin-setting-web-tls-cert"
									className="pr-8"
									placeholder="/etc/lanx/tls/cert.pem"
									value={form.web_tls_cert}
									disabled={savingWebListen}
									onChange={(event) => {
										setForm((prev) => ({
											...prev,
											web_tls_cert: event.target.value,
										}));
										setErrors((prev) => ({
											...prev,
											web_tls_cert: undefined,
											web_tls_key: undefined,
										}));
									}}
								/>
								{form.web_tls_cert.length > 0 ? (
									<button
										type="button"
										aria-label={t("Close")}
										disabled={savingWebListen}
										className="absolute top-1/2 right-2 -translate-y-1/2 rounded-sm p-0.5 text-muted-foreground transition-colors hover:text-foreground"
										onClick={() => {
											setForm((prev) => ({ ...prev, web_tls_cert: "" }));
											setErrors((prev) => ({
												...prev,
												web_tls_cert: undefined,
												web_tls_key: undefined,
											}));
										}}
									>
										<X className="h-3.5 w-3.5" aria-hidden="true" />
									</button>
								) : null}
							</div>
						</Field>
						<Field
							label={t("Admin.WebTlsKey")}
							description={t("Admin.WebTlsHint")}
							error={errors.web_tls_key}
							htmlFor="admin-setting-web-tls-key"
						>
							<div className="relative">
								<Input
									id="admin-setting-web-tls-key"
									data-testid="admin-setting-web-tls-key"
									className="pr-8"
									placeholder="/etc/lanx/tls/key.pem"
									value={form.web_tls_key}
									disabled={savingWebListen}
									onChange={(event) => {
										setForm((prev) => ({
											...prev,
											web_tls_key: event.target.value,
										}));
										setErrors((prev) => ({
											...prev,
											web_tls_cert: undefined,
											web_tls_key: undefined,
										}));
									}}
								/>
								{form.web_tls_key.length > 0 ? (
									<button
										type="button"
										aria-label={t("Close")}
										disabled={savingWebListen}
										className="absolute top-1/2 right-2 -translate-y-1/2 rounded-sm p-0.5 text-muted-foreground transition-colors hover:text-foreground"
										onClick={() => {
											setForm((prev) => ({ ...prev, web_tls_key: "" }));
											setErrors((prev) => ({
												...prev,
												web_tls_cert: undefined,
												web_tls_key: undefined,
											}));
										}}
									>
										<X className="h-3.5 w-3.5" aria-hidden="true" />
									</button>
								) : null}
							</div>
						</Field>
					</div>
				</div>

				<div className="border-t pt-4 space-y-4">
					<div className="flex flex-wrap items-center justify-between gap-2">
						<div className="flex items-center gap-2">
							<h3 className="text-sm font-medium text-foreground">
								{t("Admin.ReportListeners")}
							</h3>
							<span className="text-xs text-muted-foreground">
								{t("Admin.DynamicReload")}
							</span>
							<InfoTooltip content={t("Admin.ReportListenAddressHint")} />
						</div>
						<Button
							type="button"
							size="sm"
							variant={reportListenersDirty ? "default" : "outline"}
							disabled={!reportListenersDirty || savingReportListeners}
							data-testid="admin-setting-report-listeners-save"
							onClick={() => void handleSaveReportListeners()}
						>
							{savingReportListeners ? (
								<Loader2 className="h-4 w-4 animate-spin" aria-hidden="true" />
							) : (
								t("Save")
							)}
						</Button>
					</div>
					<div className="grid grid-cols-1 gap-4 md:grid-cols-3">
						{reportListenerRows.map((row) => (
							<Field
								key={row.key}
								label={
									<span className="inline-flex items-center gap-1.5">
										<span>{row.label}</span>
										<span
											className={
												row.active
													? "h-1.5 w-1.5 rounded-full bg-emerald-500"
													: "h-1.5 w-1.5 rounded-full bg-muted-foreground/40"
											}
											title={
												row.active
													? t("Admin.ListenerActive")
													: t("Admin.ListenerDisabled")
											}
										/>
									</span>
								}
								error={errors[row.key]}
							>
								<div className="relative">
									<Input
										data-testid={row.testId}
										className="pr-8"
										placeholder={row.placeholder}
										value={form[row.key]}
										disabled={savingReportListeners}
										onChange={(event) => {
											const nextVal = event.target.value;
											setForm((prev) => ({
												...prev,
												[row.key]: nextVal,
											}));
											setErrors((prev) => ({
												...prev,
												[row.key]: undefined,
											}));
										}}
									/>
									{form[row.key].length > 0 ? (
										<button
											type="button"
											aria-label={t("Close")}
											disabled={savingReportListeners}
											className="absolute top-1/2 right-2 -translate-y-1/2 rounded-sm p-0.5 text-muted-foreground transition-colors hover:text-foreground"
											onClick={() => {
												setForm((prev) => ({ ...prev, [row.key]: "" }));
												setErrors((prev) => ({
													...prev,
													[row.key]: undefined,
												}));
											}}
										>
											<X className="h-3.5 w-3.5" aria-hidden="true" />
										</button>
									) : null}
								</div>
							</Field>
						))}
					</div>
					{(() => {
						const showHttpTls = form.http_listen.trim().length > 0;
						const showWsTls = form.ws_listen.trim().length > 0;
						const showReloadInterval =
							showHttpTls ||
							showWsTls ||
							form.web_tls_cert.trim().length > 0 ||
							form.web_tls_key.trim().length > 0;
						if (!showHttpTls && !showWsTls && !showReloadInterval) return null;
						return (
							<div className="grid grid-cols-1 gap-4 pt-2 md:grid-cols-2">
								{showHttpTls ? (
									<>
										<Field
											label={t("Admin.HttpTlsCert")}
											description={t("Admin.ReportTlsFallbackHint")}
											error={errors.http_tls_cert}
										>
											<Input
												data-testid="admin-setting-http-tls-cert"
												placeholder="/etc/ssl/example.com/fullchain.pem"
												value={form.http_tls_cert}
												disabled={savingReportListeners}
												onChange={(event) => {
													const nextVal = event.target.value;
													setForm((prev) => ({
														...prev,
														http_tls_cert: nextVal,
													}));
													setErrors((prev) => ({
														...prev,
														http_tls_cert: undefined,
													}));
												}}
											/>
										</Field>
										<Field
											label={t("Admin.HttpTlsKey")}
											description={t("Admin.ReportTlsFallbackHint")}
											error={errors.http_tls_key}
										>
											<Input
												data-testid="admin-setting-http-tls-key"
												placeholder="/etc/ssl/example.com/privkey.pem"
												value={form.http_tls_key}
												disabled={savingReportListeners}
												onChange={(event) => {
													const nextVal = event.target.value;
													setForm((prev) => ({
														...prev,
														http_tls_key: nextVal,
													}));
													setErrors((prev) => ({
														...prev,
														http_tls_key: undefined,
													}));
												}}
											/>
										</Field>
									</>
								) : null}
								{showWsTls ? (
									<>
										<Field
											label={t("Admin.WsTlsCert")}
											description={t("Admin.ReportTlsFallbackHint")}
											error={errors.ws_tls_cert}
										>
											<Input
												data-testid="admin-setting-ws-tls-cert"
												placeholder="/etc/ssl/example.com/fullchain.pem"
												value={form.ws_tls_cert}
												disabled={savingReportListeners}
												onChange={(event) => {
													const nextVal = event.target.value;
													setForm((prev) => ({
														...prev,
														ws_tls_cert: nextVal,
													}));
													setErrors((prev) => ({
														...prev,
														ws_tls_cert: undefined,
													}));
												}}
											/>
										</Field>
										<Field
											label={t("Admin.WsTlsKey")}
											description={t("Admin.ReportTlsFallbackHint")}
											error={errors.ws_tls_key}
										>
											<Input
												data-testid="admin-setting-ws-tls-key"
												placeholder="/etc/ssl/example.com/privkey.pem"
												value={form.ws_tls_key}
												disabled={savingReportListeners}
												onChange={(event) => {
													const nextVal = event.target.value;
													setForm((prev) => ({
														...prev,
														ws_tls_key: nextVal,
													}));
													setErrors((prev) => ({
														...prev,
														ws_tls_key: undefined,
													}));
												}}
											/>
										</Field>
									</>
								) : null}
								{showReloadInterval ? (
									<Field
										label={t("Admin.TlsReloadIntervalSeconds")}
										description={t("Admin.TlsReloadIntervalHint")}
										error={errors.tls_reload_interval_seconds}
									>
										<Input
											data-testid="admin-setting-tls-reload-interval"
											type="number"
											min={10}
											max={86400}
											value={form.tls_reload_interval_seconds}
											disabled={savingReportListeners}
											onChange={(event) => {
												const nextVal = Number(event.target.value);
												setForm((prev) => ({
													...prev,
													tls_reload_interval_seconds: nextVal,
												}));
												setErrors((prev) => ({
													...prev,
													tls_reload_interval_seconds: undefined,
												}));
											}}
										/>
									</Field>
								) : null}
							</div>
						);
					})()}
				</div>

				<div
					className="border-t pt-4 space-y-4"
					data-testid="admin-setting-report-channels"
				>
					<div className="flex flex-wrap items-center justify-between gap-2">
						<div className="flex items-center gap-2">
							<h3 className="text-sm font-medium text-foreground">
								{t("Admin.ReportChannels")}
							</h3>
							<span className="text-xs text-muted-foreground">
								{t("Admin.InstallCommandOnly")}
							</span>
							<InfoTooltip content={t("Admin.ReportChannelsHint")} />
						</div>
						<Button
							type="button"
							variant="outline"
							size="sm"
							data-testid="admin-setting-report-channel-add"
							disabled={channelList.length >= MAX_REPORT_CHANNELS}
							onClick={addChannel}
							className="h-8 gap-1.5"
						>
							<Plus className="h-3.5 w-3.5" aria-hidden="true" />
							<span>{t("Admin.AddReportChannel")}</span>
						</Button>
					</div>
					{channelList.length === 0 ? (
						<p className="text-xs text-muted-foreground">
							{t("Admin.ReportChannelsEmpty")}
						</p>
					) : (
						<div className="space-y-2">
							{channelList.map((url, index) => (
								<div
									key={`report-channel-${index}`}
									className="flex items-center gap-2"
									data-testid={`admin-setting-report-channel-row-${index}`}
								>
									<span className="w-6 shrink-0 text-center font-mono text-xs text-muted-foreground">
										{index + 1}
									</span>
									<ReportChannelSchemePicker
										url={url}
										testId={`admin-setting-report-channel-scheme-${index}`}
										onSelectUrl={(nextUrl) => updateChannel(index, nextUrl)}
									/>
									<Input
										className="h-9 min-w-0 flex-1 font-mono text-xs"
										data-testid={`admin-setting-report-channel-input-${index}`}
										placeholder="https://example.com:9528"
										value={url}
										onChange={(event) =>
											updateChannel(index, event.target.value)
										}
									/>
									<Button
										type="button"
										variant="ghost"
										size="icon"
										className="h-8 w-8 shrink-0"
										aria-label={t("Admin.MoveUp")}
										data-testid={`admin-setting-report-channel-up-${index}`}
										disabled={index === 0}
										onClick={() => moveChannel(index, -1)}
									>
										<ArrowUp className="h-3.5 w-3.5" aria-hidden="true" />
									</Button>
									<Button
										type="button"
										variant="ghost"
										size="icon"
										className="h-8 w-8 shrink-0"
										aria-label={t("Admin.MoveDown")}
										data-testid={`admin-setting-report-channel-down-${index}`}
										disabled={index === channelList.length - 1}
										onClick={() => moveChannel(index, 1)}
									>
										<ArrowDown className="h-3.5 w-3.5" aria-hidden="true" />
									</Button>
									<Button
										type="button"
										variant="ghost"
										size="icon"
										className="h-8 w-8 shrink-0 text-muted-foreground hover:text-destructive"
										aria-label={t("Delete")}
										data-testid={`admin-setting-report-channel-remove-${index}`}
										onClick={() => removeChannel(index)}
									>
										<Trash2 className="h-3.5 w-3.5" aria-hidden="true" />
									</Button>
								</div>
							))}
						</div>
					)}
					{errors.report_channels ? (
						<p role="alert" className="text-xs font-medium text-destructive">
							{errors.report_channels}
						</p>
					) : null}
				</div>

				<Dialog open={restartOpen} onOpenChange={setRestartOpen}>
					<DialogContent
						className="sm:max-w-md"
						data-testid="admin-server-restart-dialog"
					>
						<DialogHeader className="space-y-3">
							<div className="flex items-center gap-2.5">
								<AlertTriangle
									className="h-6 w-6 shrink-0 text-amber-500 dark:text-amber-400"
									aria-hidden="true"
								/>
								<DialogTitle className="text-base">
									{t("Admin.RestartDialogTitle")}
								</DialogTitle>
							</div>
							<div className="flex items-center rounded-md border border-amber-500/30 bg-amber-500/10 px-3.5 py-2.5 text-sm font-medium leading-snug text-amber-700 dark:text-amber-300">
								{t("Admin.RestartDialogWarning")}
							</div>
							<DialogDescription asChild>
								<div className="space-y-1.5 text-sm leading-relaxed text-muted-foreground">
									<p>{t("Admin.RestartDialogLine1")}</p>
									<p>{t("Admin.RestartDialogLine2")}</p>
									<p>{t("Admin.RestartDialogLine3")}</p>
								</div>
							</DialogDescription>
						</DialogHeader>
						<DialogFooter className="gap-2 sm:gap-2">
							<Button
								type="button"
								variant="outline"
								disabled={restarting}
								onClick={() => setRestartOpen(false)}
							>
								{t("Cancel")}
							</Button>
							<Button
								type="button"
								variant="destructive"
								className="gap-1.5"
								disabled={restarting}
								data-testid="admin-server-restart-confirm"
								onClick={() => void handleConfirmRestart()}
							>
								{restarting ? (
									<Loader2
										className="h-4 w-4 animate-spin"
										aria-hidden="true"
									/>
								) : (
									<RotateCw className="h-4 w-4" aria-hidden="true" />
								)}
								{t("Admin.RestartConfirm")}
							</Button>
						</DialogFooter>
					</DialogContent>
				</Dialog>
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
		</div>
	);
}
