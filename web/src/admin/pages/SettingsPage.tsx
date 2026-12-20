// 系统设置页：管理站点标题、描述、单位制与 Agent 上报渠道地址，修改后自动保存
// Settings page: manages site title, description, display units, and agent report channel addresses with auto-save

import { useCallback, useEffect, useRef, useState } from "react";
import { toast } from "sonner";
import { saveAdminSettings } from "@/admin/api/settings";
import { Field } from "@/admin/components/field";
import { SettingsTab } from "@/admin/components/settings-tab";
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
import { useAdminTranslation } from "@/admin/lib/use-admin-translation";
import type { AdminSettings } from "@/admin/types/admin";

interface SettingsErrors {
	site_title?: string;
	site_description?: string;
	report_http_url?: string;
	report_ws_url?: string;
	report_tcp_url?: string;
	web_listen?: string;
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

export default function SettingsPage() {
	const { t } = useAdminTranslation();
	const { settings, error, updateSettings } = useAdminSettings();
	const [form, setForm] = useState<AdminSettings>(settings);
	const [errors, setErrors] = useState<SettingsErrors>({});
	const [generalError, setGeneralError] = useState<string | null>(null);
	const debounceRef = useRef<ReturnType<typeof setTimeout> | null>(null);

	useEffect(() => {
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
			const nextErrors: SettingsErrors = {};
			const title = candidate.site_title.trim();
			const description = candidate.site_description.trim();
			const reportHttpUrl = candidate.report_http_url.trim();
			const reportWsUrl = candidate.report_ws_url.trim();
			const reportTcpUrl = candidate.report_tcp_url.trim();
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
		async (candidate: AdminSettings) => {
			setGeneralError(null);
			const { valid, next } = validate(candidate);
			if (!valid) return;
			try {
				const saved = await saveAdminSettings(next);
				updateSettings(saved);
				toast.success(t("Admin.Saved"));
			} catch (err) {
				const message = adminErrorMessage(err);
				setGeneralError(message);
				toast.error(message);
			}
		},
		[t, updateSettings, validate],
	);

	const scheduleSave = (candidate: AdminSettings, immediate = false) => {
		if (debounceRef.current) clearTimeout(debounceRef.current);
		if (immediate) {
			void persist(candidate);
			return;
		}
		debounceRef.current = setTimeout(() => {
			void persist(candidate);
		}, 500);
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

	return (
		<div className="px-3">
			<SettingsTab className="mt-6 mb-4 w-full" />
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
					className="border-t pt-4 space-y-3"
					data-testid="admin-setting-listen-addresses"
				>
					<div className="space-y-1">
						<h3 className="text-sm font-medium text-foreground">
							{t("Admin.ListenAddresses")}
						</h3>
						<p className="text-xs leading-relaxed text-muted-foreground">
							{t("Admin.ListenAddressesHint")}
						</p>
					</div>
					<Field
						label={t("Admin.WebListenAddress")}
						description={t("Admin.WebListenAddressHint")}
						error={errors.web_listen}
					>
						<Input
							data-testid="admin-setting-web-listen"
							placeholder="127.0.0.1:9528"
							value={form.web_listen}
							onChange={(event) => update("web_listen", event.target.value)}
						/>
					</Field>
					<div className="grid grid-cols-1 gap-4 md:grid-cols-3">
						<Field
							label={t("Admin.HttpListenAddress")}
							description={t("Admin.ReportListenAddressHint")}
							error={errors.http_listen}
						>
							<Input
								data-testid="admin-setting-http-listen"
								placeholder="127.0.0.1:9529"
								value={form.http_listen}
								onChange={(event) => update("http_listen", event.target.value)}
							/>
						</Field>
						<Field
							label={t("Admin.WsListenAddress")}
							description={t("Admin.ReportListenAddressHint")}
							error={errors.ws_listen}
						>
							<Input
								data-testid="admin-setting-ws-listen"
								placeholder="127.0.0.1:9530"
								value={form.ws_listen}
								onChange={(event) => update("ws_listen", event.target.value)}
							/>
						</Field>
						<Field
							label={t("Admin.TcpListenAddress")}
							description={t("Admin.ReportListenAddressHint")}
							error={errors.tcp_listen}
						>
							<Input
								data-testid="admin-setting-tcp-listen"
								placeholder="127.0.0.1:9531"
								value={form.tcp_listen}
								onChange={(event) => update("tcp_listen", event.target.value)}
							/>
						</Field>
					</div>
				</div>
				<div
					className="border-t pt-4 space-y-3"
					data-testid="admin-setting-report-channels"
				>
					<div className="space-y-1">
						<h3 className="text-sm font-medium text-foreground">
							{t("Admin.ReportChannels")}
						</h3>
						<p className="text-xs leading-relaxed text-muted-foreground">
							{t("Admin.ReportChannelsHint")}
						</p>
					</div>
					<div className="grid grid-cols-1 gap-4 md:grid-cols-3">
						<Field
							label={t("Admin.ReportHttpUrl")}
							error={errors.report_http_url}
						>
							<Input
								data-testid="admin-setting-report-http-url"
								placeholder="https://example.com:9528"
								value={form.report_http_url}
								onChange={(event) =>
									update("report_http_url", event.target.value)
								}
							/>
						</Field>
						<Field label={t("Admin.ReportWsUrl")} error={errors.report_ws_url}>
							<Input
								data-testid="admin-setting-report-ws-url"
								placeholder="wss://example.com:9528"
								value={form.report_ws_url}
								onChange={(event) =>
									update("report_ws_url", event.target.value)
								}
							/>
						</Field>
						<Field
							label={t("Admin.ReportTcpUrl")}
							error={errors.report_tcp_url}
						>
							<Input
								data-testid="admin-setting-report-tcp-url"
								placeholder="tcp://example.com:9531"
								value={form.report_tcp_url}
								onChange={(event) =>
									update("report_tcp_url", event.target.value)
								}
							/>
						</Field>
					</div>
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
		</div>
	);
}
