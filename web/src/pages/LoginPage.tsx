// 前台登录页面，按已启用的认证方式逐页完成用户名密码、Passkey 与 TOTP 验证并处理登录回跳
//
// Dashboard sign-in page, completing username/password, Passkey, and TOTP verification page by page according to the enabled factors and handling post-login return

import { KeyRound } from "lucide-react";
import { type FormEvent, useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { useLocation, useNavigate } from "react-router-dom";
import { LanxLogo } from "@/components/LanxLogo";
import { Loader } from "@/components/loading/Loader";
import { setAuthStatus, useAuthStatus } from "@/lib/auth";
import { ApiError, CLIENT_ERROR_NETWORK } from "@/lib/http";
import {
	type AuthMethodsResponse,
	getAuthMethods,
	type LoginPayload,
	type LoginStepName,
	loginPasskeyStep,
	loginPasswordStep,
	loginTotpStep,
	loginWithFactors,
	startPasskeyAuth,
} from "@/lib/lanx-api";
import { safeInternalPath } from "@/lib/navigation";
import { resetQueryCache } from "@/lib/queryClient";
import { useRuntimeConfig } from "@/lib/runtime-config";

type LoginStep = "password" | "passkey" | "totp";

function stepOrder(methods: AuthMethodsResponse): LoginStep[] {
	const steps: LoginStep[] = [];
	if (methods.require_password) steps.push("password");
	if (methods.require_passkey) steps.push("passkey");
	if (methods.require_totp) steps.push("totp");
	return steps;
}

function base64UrlToArrayBuffer(base64url: string): ArrayBuffer {
	const base64 = base64url.replace(/-/g, "+").replace(/_/g, "/");
	const padded = base64.padEnd(Math.ceil(base64.length / 4) * 4, "=");
	const binary = atob(padded);
	const bytes = new Uint8Array(binary.length);
	for (let i = 0; i < binary.length; i += 1) {
		bytes[i] = binary.charCodeAt(i);
	}
	return bytes.buffer;
}

function arrayBufferToBase64Url(buffer: ArrayBuffer): string {
	const bytes = new Uint8Array(buffer);
	let binary = "";
	for (const byte of bytes) {
		binary += String.fromCharCode(byte);
	}
	return btoa(binary)
		.replace(/\+/g, "-")
		.replace(/\//g, "_")
		.replace(/=+$/, "");
}

function toPublicKeyRequestOptions(
	raw: Record<string, unknown>,
): PublicKeyCredentialRequestOptions {
	const source =
		typeof raw.publicKey === "object" && raw.publicKey !== null
			? (raw.publicKey as Record<string, unknown>)
			: raw;
	const challenge =
		typeof source.challenge === "string"
			? base64UrlToArrayBuffer(source.challenge)
			: (source.challenge as ArrayBuffer);
	const allowCredentials = Array.isArray(source.allowCredentials)
		? source.allowCredentials.map((item) => {
				const cred = item as Record<string, unknown>;
				return {
					...cred,
					id:
						typeof cred.id === "string"
							? base64UrlToArrayBuffer(cred.id)
							: (cred.id as ArrayBuffer),
				} as PublicKeyCredentialDescriptor;
			})
		: undefined;
	return {
		...source,
		challenge,
		allowCredentials,
	} as PublicKeyCredentialRequestOptions;
}

// 登录失败只展示固定提示，不呈现服务端返回的详细原因
// Sign-in failures show fixed messages without reflecting detailed server-side reasons
function describeLoginError(
	error: unknown,
	t: (key: string) => string,
): string {
	if (error instanceof ApiError) {
		if (error.code === CLIENT_ERROR_NETWORK)
			return t("lanx.login.errors.network");
		if (error.status === 429) return t("lanx.login.errors.rateLimited");
		if (error.status === 503 || error.code === "auth_not_configured") {
			return t("lanx.login.errors.notConfigured");
		}
		if (error.code === "invalid_totp") {
			return t("lanx.login.errors.invalidTotp");
		}
		if (error.code === "totp_required") {
			return t("lanx.login.errors.totpRequired");
		}
		if (error.code === "invalid_login_token") {
			return t("lanx.login.errors.loginExpired");
		}
		if (
			error.code === "invalid_challenge" ||
			error.code === "unknown_passkey" ||
			error.code === "invalid_passkey_signature"
		) {
			return t("lanx.login.errors.passkeyFailed");
		}
		if (error.code === "passkey_required") {
			return t("lanx.login.errors.passkeyRequired");
		}
		if (error.status === 401) return t("lanx.login.errors.invalidCredentials");
	}
	return t("lanx.login.errors.generic");
}

// 登录界面使用极简表单样式，多因素策略下每种认证方式独占一页并按账密、Passkey、TOTP 顺序推进
// The sign-in screen uses a minimal form; with multiple factors, each authentication method gets its own page in username/password, Passkey, TOTP order
export function LoginPage() {
	const { t } = useTranslation();
	const navigate = useNavigate();
	const location = useLocation();
	const authStatus = useAuthStatus();
	const version = useRuntimeConfig().server_version;
	const next = safeInternalPath(
		new URLSearchParams(location.search).get("next"),
	);
	const [methods, setMethods] = useState<AuthMethodsResponse | null>(null);
	const [stepIndex, setStepIndex] = useState(0);
	const [loginToken, setLoginToken] = useState<string | null>(null);
	const [username, setUsername] = useState("");
	const [password, setPassword] = useState("");
	const [totpCode, setTotpCode] = useState("");
	const [verifyingPasskey, setVerifyingPasskey] = useState(false);
	const [submitting, setSubmitting] = useState(false);
	const [error, setError] = useState<string | null>(null);
	const steps = methods ? stepOrder(methods) : [];
	const activeIndex = Math.min(stepIndex, Math.max(steps.length - 1, 0));
	const currentStep = steps[activeIndex];
	const multiStep = steps.length > 1;

	useEffect(() => {
		if (authStatus === "authenticated") {
			navigate(next, { replace: true });
		}
	}, [authStatus, navigate, next]);

	useEffect(() => {
		let cancelled = false;
		void getAuthMethods().then((resolved) => {
			if (!cancelled) setMethods(resolved);
		});
		return () => {
			cancelled = true;
		};
	}, []);

	const finishLogin = () => {
		setUsername("");
		setPassword("");
		setTotpCode("");
		setLoginToken(null);
		setStepIndex(0);
		setVerifyingPasskey(false);
		setSubmitting(false);
		resetQueryCache();
		setAuthStatus("authenticated");
		navigate(next, { replace: true });
	};

	const resetExpiredFlow = () => {
		setLoginToken(null);
		setStepIndex(0);
		setPassword("");
		setTotpCode("");
		setVerifyingPasskey(false);
		setSubmitting(false);
		setError(t("lanx.login.errors.loginExpired"));
	};

	const moveToStep = (nextStep: LoginStepName) => {
		const nextIndex = steps.indexOf(nextStep);
		setStepIndex(nextIndex >= 0 ? nextIndex : activeIndex + 1);
	};

	// 单一认证方式沿用一次性登录接口，多因素时每一步只提交当前认证方式
	// A single factor keeps using the one-shot login endpoint; with multiple factors, each step submits only its own factor
	const submitLogin = async (payload: LoginPayload) => {
		setSubmitting(true);
		setError(null);
		try {
			await loginWithFactors(payload);
			finishLogin();
		} catch (caught) {
			setUsername("");
			setPassword("");
			setTotpCode("");
			setError(describeLoginError(caught, t));
			setSubmitting(false);
		}
	};

	const submitPasswordStep = async () => {
		setSubmitting(true);
		setError(null);
		try {
			const result = await loginPasswordStep(username, password);
			if (result.completed) {
				finishLogin();
				return;
			}
			setLoginToken(result.login_token);
			setPassword("");
			setSubmitting(false);
			moveToStep(result.next);
		} catch (caught) {
			setUsername("");
			setPassword("");
			setSubmitting(false);
			setError(describeLoginError(caught, t));
		}
	};

	const submitTotpStep = async () => {
		setSubmitting(true);
		setError(null);
		try {
			const result = await loginTotpStep({
				...(loginToken ? { login_token: loginToken } : {}),
				totp_code: totpCode.trim(),
			});
			if (result.completed) {
				finishLogin();
				return;
			}
			setLoginToken(result.login_token);
			setSubmitting(false);
			moveToStep(result.next);
		} catch (caught) {
			setTotpCode("");
			setSubmitting(false);
			if (caught instanceof ApiError && caught.code === "invalid_login_token") {
				resetExpiredFlow();
				return;
			}
			setError(describeLoginError(caught, t));
		}
	};

	const handlePasskeyVerify = async () => {
		if (verifyingPasskey || submitting) return;
		if (
			typeof navigator === "undefined" ||
			!navigator.credentials ||
			typeof navigator.credentials.get !== "function"
		) {
			setError(t("lanx.login.errors.passkeyUnsupported"));
			return;
		}
		setVerifyingPasskey(true);
		setError(null);
		try {
			const startResponse = await startPasskeyAuth();
			const publicKey = toPublicKeyRequestOptions(startResponse);
			const credential = (await navigator.credentials.get({
				publicKey,
			})) as PublicKeyCredential | null;
			if (!credential) {
				setError(t("lanx.login.errors.passkeyFailed"));
				setVerifyingPasskey(false);
				return;
			}
			const response = credential.response as AuthenticatorAssertionResponse;
			// 服务端登录接口接收扁平的 snake_case 断言字段
			// The server login endpoint expects flat snake_case assertion fields
			const assertion: Record<string, unknown> = {
				credential_id: arrayBufferToBase64Url(credential.rawId),
				client_data_json: arrayBufferToBase64Url(response.clientDataJSON),
				authenticator_data: arrayBufferToBase64Url(response.authenticatorData),
				signature: arrayBufferToBase64Url(response.signature),
			};
			if (!multiStep) {
				setVerifyingPasskey(false);
				await submitLogin({ passkey: assertion });
				return;
			}
			const result = await loginPasskeyStep({
				...(loginToken ? { login_token: loginToken } : {}),
				passkey: assertion,
			});
			if (result.completed) {
				finishLogin();
				return;
			}
			setLoginToken(result.login_token);
			setVerifyingPasskey(false);
			moveToStep(result.next);
		} catch (caught) {
			if (caught instanceof ApiError && caught.code === "invalid_login_token") {
				resetExpiredFlow();
				return;
			}
			setError(describeLoginError(caught, t));
			setVerifyingPasskey(false);
		}
	};

	const handleSubmit = async (event: FormEvent<HTMLFormElement>) => {
		event.preventDefault();
		if (submitting || verifyingPasskey) return;
		if (currentStep === "password") {
			if (username.length === 0 || password.length === 0) {
				setError(t("lanx.login.errors.invalidCredentials"));
				return;
			}
			if (multiStep) {
				await submitPasswordStep();
			} else {
				await submitLogin({ username, password });
			}
			return;
		}
		if (currentStep === "totp") {
			if (totpCode.trim().length !== 6) {
				setError(t("lanx.login.errors.totpRequired"));
				return;
			}
			if (multiStep) {
				await submitTotpStep();
			} else {
				await submitLogin({ totp_code: totpCode.trim() });
			}
		}
	};

	return (
		<div className="flex min-h-dvh w-full flex-col items-center justify-center bg-background px-4 py-10">
			<main className="flex w-full max-w-sm flex-col items-center justify-center">
				<form
					className="flex w-full flex-col items-center gap-5"
					onSubmit={handleSubmit}
					noValidate
				>
					<section className="flex w-full flex-col items-center gap-2 text-center">
						<LanxLogo className="mb-1 h-10 w-auto" />
						<h1 className="text-xl font-semibold tracking-tight">
							{t("lanx.login.title")}
						</h1>
						<p className="text-muted-foreground text-sm leading-relaxed">
							{t("lanx.login.subtitle")}
						</p>
						{multiStep && (
							<p
								className="mt-1 rounded-full bg-muted px-2.5 py-0.5 text-muted-foreground text-xs font-medium"
								data-testid="login-step-progress"
							>
								{t("lanx.login.stepProgress", {
									current: activeIndex + 1,
									total: steps.length,
								})}
							</p>
						)}
					</section>
					{error && (
						<p
							className="w-full rounded-lg border border-red-500/30 bg-red-500/10 px-3 py-2 text-center text-xs font-medium text-red-600 dark:text-red-400"
							role="alert"
						>
							{error}
						</p>
					)}
					{methods === null && (
						<div
							className="flex h-24 w-full items-center justify-center"
							data-testid="login-methods-loading"
						>
							<Loader visible={true} />
						</div>
					)}
					{currentStep === "password" && (
						<div className="flex w-full flex-col gap-3.5">
							<label
								className="flex w-full flex-col items-start gap-1.5 text-xs font-medium text-foreground/90"
								htmlFor="login-username"
							>
								{t("lanx.login.usernameLabel")}
								<input
									id="login-username"
									name="username"
									type="text"
									autoComplete="username"
									value={username}
									onChange={(event) => setUsername(event.target.value)}
									placeholder={t("lanx.login.usernamePlaceholder")}
									className="h-10 w-full rounded-lg border border-input bg-transparent px-3 text-sm font-normal outline-none transition-colors placeholder:text-muted-foreground focus:border-ring focus:ring-2 focus:ring-ring/20"
								/>
							</label>
							<label
								className="flex w-full flex-col items-start gap-1.5 text-xs font-medium text-foreground/90"
								htmlFor="login-password"
							>
								{t("lanx.login.passwordLabel")}
								<input
									id="login-password"
									name="password"
									type="password"
									autoComplete="current-password"
									value={password}
									onChange={(event) => setPassword(event.target.value)}
									placeholder={t("lanx.login.passwordPlaceholder")}
									className="h-10 w-full rounded-lg border border-input bg-transparent px-3 text-sm font-normal outline-none transition-colors placeholder:text-muted-foreground focus:border-ring focus:ring-2 focus:ring-ring/20"
								/>
							</label>
						</div>
					)}
					{currentStep === "passkey" && (
						<div className="flex w-full flex-col items-center gap-2 text-xs font-medium text-foreground/90">
							<span className="sr-only">{t("lanx.login.passkeyLabel")}</span>
							<button
								type="button"
								onClick={() => void handlePasskeyVerify()}
								disabled={verifyingPasskey || submitting}
								className="flex h-10 w-full cursor-pointer items-center justify-center gap-2 rounded-lg bg-primary px-4 text-sm font-medium text-primary-foreground shadow-sm transition-opacity hover:opacity-90 disabled:cursor-wait disabled:opacity-50"
							>
								<KeyRound className="h-4 w-4 shrink-0" aria-hidden="true" />
								<span>
									{verifyingPasskey
										? t("lanx.login.passkeyVerifying")
										: t("lanx.login.passkeyButton")}
								</span>
							</button>
						</div>
					)}
					{currentStep === "totp" && (
						<label
							className="flex w-full flex-col items-start gap-1.5 text-xs font-medium text-foreground/90"
							htmlFor="login-totp"
						>
							{t("lanx.login.totpLabel")}
							<input
								id="login-totp"
								name="totp_code"
								type="text"
								inputMode="numeric"
								maxLength={6}
								autoComplete="one-time-code"
								value={totpCode}
								onChange={(event) =>
									setTotpCode(event.target.value.replace(/\D/g, "").slice(0, 6))
								}
								placeholder={t("lanx.login.totpPlaceholder")}
								className="h-10 w-full rounded-lg border border-input bg-transparent px-3 text-center font-mono text-base font-normal tracking-[0.35em] outline-none transition-colors placeholder:font-sans placeholder:text-sm placeholder:tracking-normal placeholder:text-muted-foreground focus:border-ring focus:ring-2 focus:ring-ring/20"
							/>
						</label>
					)}
					{(currentStep === "password" || currentStep === "totp") && (
						<button
							type="submit"
							className="flex h-10 w-full cursor-pointer items-center justify-center gap-2 rounded-lg bg-primary px-4 text-sm font-medium text-primary-foreground shadow-sm transition-opacity hover:opacity-90 disabled:cursor-wait disabled:opacity-50"
							disabled={submitting}
						>
							<span>
								{submitting
									? t(
											multiStep && currentStep === "password"
												? "lanx.login.verifying"
												: "lanx.login.submitting",
										)
									: multiStep && currentStep === "password"
										? t("lanx.login.next")
										: t("lanx.login.submit")}
							</span>
							{submitting && <Loader visible={true} />}
						</button>
					)}
				</form>
			</main>
			{version && (
				<p
					className="mt-6 text-[13px] font-light tracking-tight text-neutral-600/50 dark:text-neutral-300/50"
					data-testid="login-version"
				>
					{`Lanx v${version}`}
				</p>
			)}
		</div>
	);
}

export default LoginPage;
