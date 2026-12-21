// WebUI 服务设置区块：管理监听地址、WebUI TLS 证书/私钥路径与服务端重启确认弹窗
// WebUI service section: manages listen address, WebUI TLS cert/key paths, and server restart confirmation dialog

import { AlertTriangle, Loader2, RotateCw, X } from "lucide-react";
import { type Dispatch, type SetStateAction, useState } from "react";
import { toast } from "sonner";
import { restartServer, saveAdminSettingsPatch } from "@/admin/api/settings";
import { Field } from "@/admin/components/field";
import { InfoTooltip } from "@/admin/components/info-tooltip";
import type { useSaveStatus } from "@/admin/components/save-status";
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
import { adminErrorMessage } from "@/admin/lib/errors";
import { useAdminTranslation } from "@/admin/lib/use-admin-translation";
import type { AdminSettings } from "@/admin/types/admin";
import { isSocketAddr, type SettingsErrors } from "./validation";

interface WebServiceSectionProps {
	settings: AdminSettings;
	form: AdminSettings;
	setForm: Dispatch<SetStateAction<AdminSettings>>;
	errors: SettingsErrors;
	setErrors: Dispatch<SetStateAction<SettingsErrors>>;
	saveStatus: ReturnType<typeof useSaveStatus>;
	updateSettings: (next: AdminSettings) => void;
}

export function WebServiceSection({
	settings,
	form,
	setForm,
	errors,
	setErrors,
	saveStatus,
	updateSettings,
}: WebServiceSectionProps) {
	const { t } = useAdminTranslation();
	const [savingWebListen, setSavingWebListen] = useState(false);
	const [restartOpen, setRestartOpen] = useState(false);
	const [restarting, setRestarting] = useState(false);

	const webServiceDirty =
		form.web_listen.trim() !== settings.web_listen.trim() ||
		form.web_tls_cert.trim() !== settings.web_tls_cert.trim() ||
		form.web_tls_key.trim() !== settings.web_tls_key.trim();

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

	return (
		<>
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
								<Loader2 className="h-4 w-4 animate-spin" aria-hidden="true" />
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
								<Loader2 className="h-4 w-4 animate-spin" aria-hidden="true" />
							) : (
								<RotateCw className="h-4 w-4" aria-hidden="true" />
							)}
							{t("Admin.RestartConfirm")}
						</Button>
					</DialogFooter>
				</DialogContent>
			</Dialog>
		</>
	);
}
