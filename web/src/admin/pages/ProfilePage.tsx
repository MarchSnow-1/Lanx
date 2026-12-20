// 个人信息与安全设置页：居中展示头像与用户名，并在右侧提供登录认证策略、TOTP 动态口令与 Passkey 管理
// Profile & security page: centered avatar/username on the left and login policy, TOTP, and Passkey management on the right

import {
	Check,
	Copy,
	Eye,
	EyeOff,
	KeyRound,
	ShieldCheck,
	Smartphone,
	Trash2,
	UserRound,
} from "lucide-react";
import { QRCodeSVG } from "qrcode.react";
import { useCallback, useEffect, useState } from "react";
import { toast } from "sonner";
import {
	base64urlToBuffer,
	bufferToBase64url,
	deletePasskey,
	disableTotp,
	enableTotp,
	fetchSecurityStatus,
	finishPasskeyRegistration,
	type PasskeyInfo,
	type SecurityPolicy,
	setupTotp,
	startPasskeyRegistration,
	type TotpSetupResponse,
	updateSecurityPolicy,
} from "@/admin/api/security";
import { ProfileDialog } from "@/admin/components/profile-dialog";
import { Avatar, AvatarFallback } from "@/admin/components/ui/avatar";
import { Button } from "@/admin/components/ui/button";
import {
	Card,
	CardContent,
	CardDescription,
	CardHeader,
	CardTitle,
} from "@/admin/components/ui/card";
import { Checkbox } from "@/admin/components/ui/checkbox";
import {
	Dialog,
	DialogClose,
	DialogContent,
	DialogDescription,
	DialogFooter,
	DialogHeader,
	DialogTitle,
	DialogTrigger,
} from "@/admin/components/ui/dialog";
import { Input } from "@/admin/components/ui/input";
import { Label } from "@/admin/components/ui/label";
import { useAsyncResource } from "@/admin/hooks/useAsyncResource";
import { useAuth } from "@/admin/hooks/useAuth";
import { useMediaQuery } from "@/admin/hooks/useMediaQuery";
import { useAdminSettings } from "@/admin/hooks/useSettings";
import { adminErrorMessage } from "@/admin/lib/errors";
import { useAdminTranslation } from "@/admin/lib/use-admin-translation";
import { cn, copyToClipboard } from "@/admin/lib/utils";

const DEFAULT_POLICY: SecurityPolicy = {
	require_password: true,
	require_totp: false,
	require_passkey: false,
};

export default function ProfilePage() {
	const { t } = useAdminTranslation();
	const { settings } = useAdminSettings();
	const { profile, refreshProfile } = useAuth();
	const isDesktop = useMediaQuery("(min-width: 890px)");

	const securityLoader = useCallback(
		(signal: AbortSignal) => fetchSecurityStatus(signal),
		[],
	);
	const { data: securityData, refresh: reloadSecurity } =
		useAsyncResource(securityLoader);

	const [policy, setPolicy] = useState<SecurityPolicy>(DEFAULT_POLICY);
	const [savingPolicy, setSavingPolicy] = useState(false);

	const [totpSetup, setTotpSetup] = useState<TotpSetupResponse | null>(null);
	const [totpCode, setTotpCode] = useState("");
	const [totpBusy, setTotpBusy] = useState(false);
	const [totpSecretVisible, setTotpSecretVisible] = useState(false);
	const [totpUriVisible, setTotpUriVisible] = useState(false);
	const [copiedField, setCopiedField] = useState<"secret" | "uri" | null>(null);

	const [disableOpen, setDisableOpen] = useState(false);
	const [disablePassword, setDisablePassword] = useState("");

	const [passkeyName, setPasskeyName] = useState("");
	const [passkeyBusy, setPasskeyBusy] = useState(false);

	useEffect(() => {
		if (securityData) {
			setPolicy(securityData.policy);
		}
	}, [securityData]);

	const totpEnabled = securityData?.totp_enabled ?? false;
	const passkeys: PasskeyInfo[] = securityData?.passkeys ?? [];
	const username = profile?.username ?? "";
	const enabledFactorCount =
		Number(policy.require_password) +
		Number(policy.require_totp) +
		Number(policy.require_passkey);
	const passwordLocked = policy.require_password && enabledFactorCount === 1;
	const totpLocked = policy.require_totp && enabledFactorCount === 1;
	const passkeyLocked = policy.require_passkey && enabledFactorCount === 1;

	const updateProfile = useCallback(async () => {
		await refreshProfile();
	}, [refreshProfile]);

	const handleCopy = async (text: string, field: "secret" | "uri") => {
		const ok = await copyToClipboard(text);
		if (!ok) {
			toast.error(t("Admin.CopyFailed"));
			return;
		}
		setCopiedField(field);
		setTimeout(() => setCopiedField(null), 1500);
	};

	const handlePolicyChange = async (
		key: keyof SecurityPolicy,
		checked: boolean,
	) => {
		if (savingPolicy) return;
		const previous = policy;
		const next = { ...policy, [key]: checked };
		if (!next.require_password && !next.require_totp && !next.require_passkey) {
			toast.error(t("Admin.Security.PolicyAtLeastOne"));
			return;
		}
		setPolicy(next);
		setSavingPolicy(true);
		try {
			const updated = await updateSecurityPolicy(next);
			setPolicy(updated);
			toast.success(t("Admin.Security.PolicySaved"));
			await reloadSecurity();
		} catch (error) {
			setPolicy(previous);
			toast.error(adminErrorMessage(error));
		} finally {
			setSavingPolicy(false);
		}
	};

	const handleSetupTotp = async () => {
		setTotpBusy(true);
		try {
			const setup = await setupTotp();
			setTotpSetup(setup);
			setTotpCode("");
			setTotpSecretVisible(false);
			setTotpUriVisible(false);
		} catch (error) {
			toast.error(adminErrorMessage(error));
		} finally {
			setTotpBusy(false);
		}
	};

	const handleEnableTotp = async (event: React.FormEvent<HTMLFormElement>) => {
		event.preventDefault();
		const code = totpCode.trim();
		if (!/^\d{6}$/.test(code)) {
			toast.error(t("Admin.Security.TotpCodeInvalid"));
			return;
		}
		setTotpBusy(true);
		try {
			await enableTotp(code);
			setTotpSetup(null);
			setTotpCode("");
			setTotpSecretVisible(false);
			setTotpUriVisible(false);
			toast.success(t("Admin.Security.TotpEnabledSuccess"));
			await reloadSecurity();
		} catch (error) {
			toast.error(adminErrorMessage(error));
		} finally {
			setTotpBusy(false);
		}
	};

	const handleDisableTotp = async (event: React.FormEvent<HTMLFormElement>) => {
		event.preventDefault();
		if (!disablePassword) {
			toast.error(t("Admin.PasswordRequired"));
			return;
		}
		setTotpBusy(true);
		try {
			await disableTotp(disablePassword);
			setDisableOpen(false);
			setDisablePassword("");
			toast.success(t("Admin.Security.TotpDisabledSuccess"));
			await reloadSecurity();
		} catch (error) {
			toast.error(adminErrorMessage(error));
		} finally {
			setTotpBusy(false);
		}
	};

	const handleRegisterPasskey = async (
		event: React.FormEvent<HTMLFormElement>,
	) => {
		event.preventDefault();
		const trimmed = passkeyName.trim();
		if (!trimmed) {
			toast.error(t("Admin.Security.PasskeyNameRequired"));
			return;
		}
		if (
			typeof navigator === "undefined" ||
			!navigator.credentials ||
			typeof navigator.credentials.create !== "function"
		) {
			toast.error(t("Admin.Security.PasskeyUnsupported"));
			return;
		}
		setPasskeyBusy(true);
		try {
			const options = await startPasskeyRegistration(trimmed);
			const publicKey: PublicKeyCredentialCreationOptions = {
				challenge: base64urlToBuffer(options.challenge),
				rp: options.rp,
				user: {
					...options.user,
					id: base64urlToBuffer(options.user.id),
				},
				pubKeyCredParams: options.pubKeyCredParams,
				timeout: options.timeout,
				excludeCredentials: options.excludeCredentials?.map((cred) => ({
					...cred,
					id: base64urlToBuffer(cred.id),
				})),
				authenticatorSelection: options.authenticatorSelection,
				attestation: options.attestation,
			};
			const credential = (await navigator.credentials.create({
				publicKey,
			})) as PublicKeyCredential | null;
			if (!credential) {
				throw new Error("Passkey creation cancelled");
			}
			const response = credential.response as AuthenticatorAttestationResponse;
			await finishPasskeyRegistration({
				name: trimmed,
				client_data_json: bufferToBase64url(response.clientDataJSON),
				attestation_object: bufferToBase64url(response.attestationObject),
			});
			setPasskeyName("");
			toast.success(t("Admin.Security.PasskeyRegistered"));
			await reloadSecurity();
		} catch (error) {
			toast.error(adminErrorMessage(error));
		} finally {
			setPasskeyBusy(false);
		}
	};

	const handleDeletePasskey = async (id: string) => {
		if (policy.require_passkey && passkeys.length <= 1) {
			toast.error(t("Admin.Security.PasskeyRequiredKeepOne"));
			return;
		}
		setPasskeyBusy(true);
		try {
			await deletePasskey(id);
			toast.success(t("Admin.Security.PasskeyDeleted"));
			await reloadSecurity();
		} catch (error) {
			toast.error(adminErrorMessage(error));
		} finally {
			setPasskeyBusy(false);
		}
	};

	if (!profile) return null;

	return (
		<div
			className={`flex px-3 py-8 gap-8 ${isDesktop ? "items-start" : "flex-col"}`}
			data-testid="admin-profile-page"
		>
			<div
				className={`flex flex-col items-center text-center shrink-0 ${isDesktop ? "w-[300px]" : "w-full"}`}
			>
				<Avatar
					className={`${isDesktop ? "h-[240px] w-[240px]" : "h-[150px] w-[150px]"} border-foreground border-[1px]`}
				>
					<AvatarFallback
						className="bg-muted text-foreground"
						data-testid="admin-profile-avatar"
					>
						<UserRound
							className={
								isDesktop ? "h-[140px] w-[140px]" : "h-[90px] w-[90px]"
							}
							aria-hidden="true"
						/>
					</AvatarFallback>
				</Avatar>
				<p className="mt-4 text-3xl font-semibold break-all">{username}</p>
				<ProfileDialog
					username={username}
					onUpdated={updateProfile}
					className="flex mt-4 justify-center items-center w-full max-w-[240px] rounded-lg"
				/>
			</div>

			<div className="flex-1 min-w-0 flex flex-col gap-4">
				<Card data-testid="admin-security-policy-card">
					<CardHeader>
						<CardTitle className="flex gap-2 text-xl items-center">
							<ShieldCheck aria-hidden="true" />
							{t("Admin.Security.PolicyTitle")}
						</CardTitle>
						<CardDescription>
							{t("Admin.Security.PolicyDescription")}
						</CardDescription>
					</CardHeader>
					<CardContent className="flex flex-col gap-4">
						<div className="flex flex-col gap-3">
							<label
								htmlFor="policy-require-password"
								className={`flex items-center gap-3 ${passwordLocked ? "opacity-50 cursor-not-allowed" : "cursor-pointer"}`}
							>
								<Checkbox
									id="policy-require-password"
									checked={policy.require_password}
									disabled={savingPolicy || passwordLocked}
									onCheckedChange={(checked) =>
										void handlePolicyChange(
											"require_password",
											checked === true,
										)
									}
									data-testid="policy-require-password"
								/>
								<span>{t("Admin.Security.RequirePassword")}</span>
							</label>
							<label
								htmlFor="policy-require-totp"
								className={`flex items-center gap-3 ${totpEnabled && !totpLocked ? "cursor-pointer" : "opacity-50 cursor-not-allowed"}`}
							>
								<Checkbox
									id="policy-require-totp"
									checked={policy.require_totp}
									disabled={!totpEnabled || savingPolicy || totpLocked}
									onCheckedChange={(checked) =>
										void handlePolicyChange("require_totp", checked === true)
									}
									data-testid="policy-require-totp"
								/>
								<span>{t("Admin.Security.RequireTotp")}</span>
							</label>
							<label
								htmlFor="policy-require-passkey"
								className={`flex items-center gap-3 ${passkeys.length > 0 && !passkeyLocked ? "cursor-pointer" : "opacity-50 cursor-not-allowed"}`}
							>
								<Checkbox
									id="policy-require-passkey"
									checked={policy.require_passkey}
									disabled={
										passkeys.length === 0 || savingPolicy || passkeyLocked
									}
									onCheckedChange={(checked) =>
										void handlePolicyChange("require_passkey", checked === true)
									}
									data-testid="policy-require-passkey"
								/>
								<span>{t("Admin.Security.RequirePasskey")}</span>
							</label>
						</div>
					</CardContent>
				</Card>

				<Card data-testid="admin-security-totp-card">
					<CardHeader>
						<CardTitle className="flex gap-2 text-xl items-center">
							<Smartphone aria-hidden="true" />
							{t("Admin.Security.TotpTitle")}
							{totpEnabled ? (
								<span
									className="ml-2 rounded-full bg-emerald-500/15 px-2.5 py-0.5 text-xs font-medium text-emerald-600 dark:text-emerald-400"
									data-testid="totp-enabled-badge"
								>
									{t("Admin.Security.TotpEnabledBadge")}
								</span>
							) : (
								<span
									className="ml-2 rounded-full bg-muted px-2.5 py-0.5 text-xs font-medium text-muted-foreground"
									data-testid="totp-disabled-badge"
								>
									{t("Admin.Security.TotpDisabledBadge")}
								</span>
							)}
						</CardTitle>
					</CardHeader>
					<CardContent className="flex flex-col gap-4">
						{!totpEnabled && !totpSetup && (
							<div className="flex flex-col items-start gap-3 sm:flex-row sm:items-center sm:justify-between">
								<p className="text-sm leading-relaxed text-muted-foreground">
									{t("Admin.Security.TotpDisabledHint")}
								</p>
								<Button
									type="button"
									size="sm"
									onClick={handleSetupTotp}
									disabled={totpBusy}
									data-testid="totp-enable-button"
									className="shrink-0"
								>
									{t("Admin.Security.EnableTotp")}
								</Button>
							</div>
						)}

						{!totpEnabled && totpSetup && (
							<form
								onSubmit={handleEnableTotp}
								className="flex flex-col gap-4"
								data-testid="totp-setup-form"
							>
								<div className="flex flex-col gap-4 sm:flex-row sm:items-center sm:justify-between">
									<div className="flex min-w-0 flex-1 flex-col gap-2">
										<Label className="text-base font-medium">
											{t("Admin.Security.TotpQrLabel")}
										</Label>
										<p className="text-sm leading-relaxed text-muted-foreground">
											{t("Admin.Security.TotpQrDescription")}
										</p>
										<ol className="list-inside list-decimal space-y-1 text-xs leading-relaxed text-muted-foreground">
											<li>{t("Admin.Security.TotpQrStep1")}</li>
											<li>{t("Admin.Security.TotpQrStep2")}</li>
											<li>{t("Admin.Security.TotpQrStep3")}</li>
										</ol>
									</div>
									<div
										className="w-fit shrink-0 rounded-lg bg-white p-3"
										data-testid="totp-qr-code"
									>
										<QRCodeSVG
											value={totpSetup.otpauth_uri}
											size={160}
											level="M"
											fgColor="#000000"
											bgColor="#ffffff"
											role="img"
											aria-label={t("Admin.Security.TotpQrLabel")}
										/>
									</div>
								</div>
								<div className="flex flex-col gap-1.5">
									<Label>{t("Admin.Security.TotpSecretLabel")}</Label>
									<div className="flex items-center gap-2">
										<div className="relative min-w-0 flex-1">
											<Input
												readOnly
												value={totpSetup.secret}
												data-testid="totp-secret-input"
												className={cn(
													"pr-10",
													!settings.reduce_motion &&
														"transition-[filter] duration-300 ease-out",
													totpSecretVisible
														? "select-text blur-[0px]"
														: "select-none blur-[5px]",
												)}
											/>
											<Button
												type="button"
												variant="ghost"
												size="icon"
												className="absolute top-1/2 right-1 h-8 w-8 -translate-y-1/2 text-muted-foreground hover:bg-transparent hover:text-foreground"
												aria-label={t(
													totpSecretVisible
														? "Admin.Security.HideSecret"
														: "Admin.Security.ShowSecret",
												)}
												title={t(
													totpSecretVisible
														? "Admin.Security.HideSecret"
														: "Admin.Security.ShowSecret",
												)}
												data-testid="totp-secret-toggle"
												onClick={() =>
													setTotpSecretVisible((visible) => !visible)
												}
											>
												{totpSecretVisible ? (
													<EyeOff aria-hidden="true" />
												) : (
													<Eye aria-hidden="true" />
												)}
											</Button>
										</div>
										<Button
											type="button"
											variant="outline"
											size="sm"
											onClick={() => handleCopy(totpSetup.secret, "secret")}
											data-testid="totp-copy-secret"
										>
											{copiedField === "secret" ? (
												<Check className="h-4 w-4" />
											) : (
												<Copy className="h-4 w-4" />
											)}
										</Button>
									</div>
								</div>
								<div className="flex flex-col gap-1.5">
									<Label>{t("Admin.Security.TotpUriLabel")}</Label>
									<div className="flex items-center gap-2">
										<div className="relative min-w-0 flex-1">
											<Input
												readOnly
												value={totpSetup.otpauth_uri}
												data-testid="totp-uri-input"
												className={cn(
													"pr-10",
													!settings.reduce_motion &&
														"transition-[filter] duration-300 ease-out",
													totpUriVisible
														? "select-text blur-[0px]"
														: "select-none blur-[5px]",
												)}
											/>
											<Button
												type="button"
												variant="ghost"
												size="icon"
												className="absolute top-1/2 right-1 h-8 w-8 -translate-y-1/2 text-muted-foreground hover:bg-transparent hover:text-foreground"
												aria-label={t(
													totpUriVisible
														? "Admin.Security.HideSecret"
														: "Admin.Security.ShowSecret",
												)}
												title={t(
													totpUriVisible
														? "Admin.Security.HideSecret"
														: "Admin.Security.ShowSecret",
												)}
												data-testid="totp-uri-toggle"
												onClick={() => setTotpUriVisible((visible) => !visible)}
											>
												{totpUriVisible ? (
													<EyeOff aria-hidden="true" />
												) : (
													<Eye aria-hidden="true" />
												)}
											</Button>
										</div>
										<Button
											type="button"
											variant="outline"
											size="sm"
											onClick={() => handleCopy(totpSetup.otpauth_uri, "uri")}
											data-testid="totp-copy-uri"
										>
											{copiedField === "uri" ? (
												<Check className="h-4 w-4" />
											) : (
												<Copy className="h-4 w-4" />
											)}
										</Button>
									</div>
								</div>
								<div className="flex flex-col gap-1.5">
									<Label htmlFor="totp-verify-code">
										{t("Admin.Security.TotpCodeLabel")}
									</Label>
									<div className="flex items-center gap-2">
										<Input
											id="totp-verify-code"
											value={totpCode}
											onChange={(e) => setTotpCode(e.target.value)}
											placeholder="000000"
											maxLength={6}
											data-testid="totp-code-input"
										/>
										<Button
											type="submit"
											disabled={totpBusy}
											data-testid="totp-confirm-enable"
										>
											{t("Admin.Security.ConfirmEnable")}
										</Button>
									</div>
								</div>
							</form>
						)}

						{totpEnabled && (
							<div className="flex flex-col items-start gap-3 sm:flex-row sm:items-center sm:justify-between">
								<p className="text-sm leading-relaxed text-muted-foreground">
									{t("Admin.Security.TotpEnabledHint")}
								</p>
								<Dialog
									open={disableOpen}
									onOpenChange={(next) => {
										setDisableOpen(next);
										if (!next) setDisablePassword("");
									}}
								>
									<DialogTrigger asChild>
										<Button
											type="button"
											variant="destructive"
											size="sm"
											className="shrink-0"
											data-testid="totp-disable-button"
											onClick={(event) => {
												if (totpLocked) {
													event.preventDefault();
													toast.error(t("Admin.Security.PolicyAtLeastOne"));
												}
											}}
										>
											{t("Admin.Security.DisableTotp")}
										</Button>
									</DialogTrigger>
									<DialogContent>
										<DialogHeader>
											<DialogTitle>
												{t("Admin.Security.DisableTotp")}
											</DialogTitle>
											<DialogDescription>
												{t("Admin.Security.DisableTotpPrompt")}
											</DialogDescription>
										</DialogHeader>
										<form
											onSubmit={handleDisableTotp}
											className="flex flex-col gap-4"
										>
											<div className="flex flex-col gap-1.5">
												<Label htmlFor="totp-disable-password">
													{t("Admin.Security.CurrentPassword")}
												</Label>
												<Input
													id="totp-disable-password"
													type="password"
													value={disablePassword}
													onChange={(e) => setDisablePassword(e.target.value)}
													data-testid="totp-disable-password-input"
												/>
											</div>
											<DialogFooter>
												<DialogClose asChild>
													<Button type="button" variant="outline">
														{t("Close")}
													</Button>
												</DialogClose>
												<Button
													type="submit"
													variant="destructive"
													disabled={totpBusy}
													data-testid="totp-confirm-disable"
												>
													{t("Admin.Security.ConfirmDisable")}
												</Button>
											</DialogFooter>
										</form>
									</DialogContent>
								</Dialog>
							</div>
						)}
					</CardContent>
				</Card>

				<Card data-testid="admin-security-passkeys-card">
					<CardHeader>
						<CardTitle className="flex gap-2 text-xl items-center">
							<KeyRound aria-hidden="true" />
							{t("Admin.Security.PasskeysTitle")}
						</CardTitle>
					</CardHeader>
					<CardContent className="flex flex-col gap-4">
						<form
							onSubmit={handleRegisterPasskey}
							className="flex items-center gap-2"
						>
							<Input
								value={passkeyName}
								onChange={(e) => setPasskeyName(e.target.value)}
								placeholder={t("Admin.Security.PasskeyNamePlaceholder")}
								data-testid="passkey-name-input"
							/>
							<Button
								type="submit"
								disabled={passkeyBusy}
								data-testid="passkey-register-button"
							>
								{t("Admin.Security.RegisterPasskey")}
							</Button>
						</form>

						{passkeys.length === 0 ? (
							<p
								className="text-sm text-muted-foreground"
								data-testid="passkey-empty"
							>
								{t("Admin.Security.PasskeyEmpty")}
							</p>
						) : (
							<ul className="flex flex-col gap-2" data-testid="passkey-list">
								{passkeys.map((pk) => (
									<li
										key={pk.id}
										className="flex items-center justify-between rounded-md border px-3 py-2"
										data-testid={`passkey-item-${pk.id}`}
									>
										<div className="flex flex-col">
											<span className="font-medium">{pk.name}</span>
											{pk.created_at && (
												<span className="text-xs text-muted-foreground">
													{pk.created_at}
												</span>
											)}
										</div>
										<Button
											type="button"
											variant="ghost"
											size="sm"
											onClick={() => handleDeletePasskey(pk.id)}
											disabled={passkeyBusy}
											aria-label={t("Admin.Security.DeletePasskey")}
											data-testid={`passkey-delete-${pk.id}`}
										>
											<Trash2 className="h-4 w-4 text-destructive" />
										</Button>
									</li>
								))}
							</ul>
						)}
					</CardContent>
				</Card>
			</div>
		</div>
	);
}
