// 系统设置页：管理站点标题、描述、单位制、WebUI 服务、上报监听与上报渠道列表
// Settings page: manages site title, description, display units, WebUI service, report listeners, and report channels

import { useCallback, useEffect, useState } from "react";
import { Field } from "@/admin/components/field";
import { SaveStatusIndicator } from "@/admin/components/save-status";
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
import {
	type AutoSaveValidationResult,
	useAutoSaveSettings,
} from "@/admin/hooks/useAutoSaveSettings";
import {
	isValidReportChannelUrl,
	MAX_REPORT_CHANNELS,
	resolveReportChannels,
} from "@/admin/lib/report-channels";
import { useAdminTranslation } from "@/admin/lib/use-admin-translation";
import type { AdminSettings } from "@/admin/types/admin";
import { ReportChannelsSection } from "./settings/ReportChannelsSection";
import { ReportListenersSection } from "./settings/ReportListenersSection";
import {
	isSocketAddr,
	isUrlWithProtocols,
	type SettingsErrors,
} from "./settings/validation";
import { WebServiceSection } from "./settings/WebServiceSection";

export default function SettingsPage() {
	const { t } = useAdminTranslation();

	const validate = useCallback(
		(candidate: AdminSettings): AutoSaveValidationResult<SettingsErrors> => {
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
			const missedReports = Math.round(
				Number(candidate.offline_missed_reports),
			);
			if (
				!Number.isFinite(missedReports) ||
				missedReports < 2 ||
				missedReports > 20
			) {
				nextErrors.offline_missed_reports = t(
					"Admin.ValidationOfflineMissedReports",
				);
			}
			return {
				errors: nextErrors,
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
					offline_missed_reports: missedReports,
				},
			};
		},
		[t],
	);

	const {
		settings,
		externalSettings,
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
	} = useAutoSaveSettings<SettingsErrors>({
		validate,
	});

	const [channelList, setChannelList] = useState<string[]>(() =>
		resolveReportChannels(externalSettings),
	);

	useEffect(() => {
		setChannelList(resolveReportChannels(externalSettings));
	}, [externalSettings]);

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
					label={t("Admin.OfflineMissedReports")}
					description={t("Admin.OfflineMissedReportsHint")}
					error={errors.offline_missed_reports}
				>
					<Input
						data-testid="admin-setting-offline-missed-reports"
						type="number"
						min={2}
						max={20}
						value={String(form.offline_missed_reports)}
						onChange={(event) =>
							update("offline_missed_reports", Number(event.target.value))
						}
					/>
				</Field>

				<WebServiceSection
					settings={settings}
					form={form}
					setForm={setForm}
					errors={errors}
					setErrors={setErrors}
					saveStatus={saveStatus}
					updateSettings={updateSettings}
				/>

				<ReportListenersSection
					settings={settings}
					form={form}
					setForm={setForm}
					errors={errors}
					setErrors={setErrors}
					setGeneralError={setGeneralError}
					saveStatus={saveStatus}
					updateSettings={updateSettings}
				/>

				<ReportChannelsSection
					channelList={channelList}
					error={errors.report_channels}
					onAdd={addChannel}
					onUpdate={updateChannel}
					onMove={moveChannel}
					onRemove={removeChannel}
				/>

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
