// 上报协议监听区块：管理动态重载的 HTTP/WS/TCP 监听地址及按需显示的独立 TLS 证书与热加载间隔
// Report listeners section: manages dynamically reloaded HTTP/WS/TCP listen addresses, conditional per-protocol TLS cert paths, and reload interval

import { Loader2, X } from "lucide-react";
import { type Dispatch, type SetStateAction, useState } from "react";
import { toast } from "sonner";
import { saveAdminSettingsPatch } from "@/admin/api/settings";
import { Field } from "@/admin/components/field";
import { InfoTooltip } from "@/admin/components/info-tooltip";
import type { useSaveStatus } from "@/admin/components/save-status";
import { Button } from "@/admin/components/ui/button";
import { Input } from "@/admin/components/ui/input";
import { adminErrorMessage } from "@/admin/lib/errors";
import { useAdminTranslation } from "@/admin/lib/use-admin-translation";
import type { AdminSettings } from "@/admin/types/admin";
import { isSocketAddr, type SettingsErrors } from "./validation";

interface ReportListenersSectionProps {
	settings: AdminSettings;
	form: AdminSettings;
	setForm: Dispatch<SetStateAction<AdminSettings>>;
	errors: SettingsErrors;
	setErrors: Dispatch<SetStateAction<SettingsErrors>>;
	setGeneralError: Dispatch<SetStateAction<string | null>>;
	saveStatus: ReturnType<typeof useSaveStatus>;
	updateSettings: (next: AdminSettings) => void;
}

export function ReportListenersSection({
	settings,
	form,
	setForm,
	errors,
	setErrors,
	setGeneralError,
	saveStatus,
	updateSettings,
}: ReportListenersSectionProps) {
	const { t } = useAdminTranslation();
	const [savingReportListeners, setSavingReportListeners] = useState(false);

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

	const showHttpTls = form.http_listen.trim().length > 0;
	const showWsTls = form.ws_listen.trim().length > 0;
	const showReloadInterval =
		showHttpTls ||
		showWsTls ||
		form.web_tls_cert.trim().length > 0 ||
		form.web_tls_key.trim().length > 0;

	return (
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
			{showHttpTls || showWsTls || showReloadInterval ? (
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
			) : null}
		</div>
	);
}
