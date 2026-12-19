// 前台登录页面，展示极简用户名与密码表单并处理登录回跳
//
// Dashboard sign-in page with a minimal username and password form and post-login return

import { type FormEvent, useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { useLocation, useNavigate } from "react-router-dom";
import { Loader } from "@/components/loading/Loader";
import { setAuthStatus, useAuthStatus } from "@/lib/auth";
import { ApiError, CLIENT_ERROR_NETWORK } from "@/lib/http";
import {
	type AuthMethodsResponse,
	getAuthMethods,
	type LoginPayload,
	loginWithFactors,
	startPasskeyAuth,
} from "@/lib/lanx-api";
import { safeInternalPath } from "@/lib/navigation";
import { resetQueryCache } from "@/lib/queryClient";
import { useRuntimeConfig } from "@/lib/runtime-config";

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
		if (error.status === 401) return t("lanx.login.errors.invalidCredentials");
		if (error.status === 429) return t("lanx.login.errors.rateLimited");
		if (error.status === 503 || error.code === "auth_not_configured") {
			return t("lanx.login.errors.notConfigured");
		}
	}
	return t("lanx.login.errors.generic");
}

// 登录界面使用极简表单样式，支持用户名密码与 next 回跳
// Sign-in screen uses a minimal form and supports username/password plus next redirection
export function LoginPage() {
	const { t } = useTranslation();
	const navigate = useNavigate();
	const location = useLocation();
	const authStatus = useAuthStatus();
	const version = useRuntimeConfig().server_version;
	const next = safeInternalPath(
		new URLSearchParams(location.search).get("next"),
	);
	const [methods, setMethods] = useState<AuthMethodsResponse>({
		require_password: true,
		require_totp: false,
		require_passkey: false,
	});
	const [username, setUsername] = useState("");
	const [password, setPassword] = useState("");
	const [totpCode, setTotpCode] = useState("");
	const [passkeyAssertion, setPasskeyAssertion] = useState<Record<
		string,
		unknown
	> | null>(null);
	const [verifyingPasskey, setVerifyingPasskey] = useState(false);
	const [submitting, setSubmitting] = useState(false);
	const [error, setError] = useState<string | null>(null);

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

	const submitLogin = async (payload: LoginPayload) => {
		setSubmitting(true);
		setError(null);
		try {
			await loginWithFactors(payload);
			// 登录成功后先清空临时凭据与旧会话缓存，再切换登录态并回跳
			// On success clear transient credentials and the previous query cache before switching auth state and redirecting
			setUsername("");
			setPassword("");
			setTotpCode("");
			setPasskeyAssertion(null);
			resetQueryCache();
			setAuthStatus("authenticated");
			navigate(next, { replace: true });
		} catch (caught) {
			// 失败只显示固定提示并清空输入框，不回显服务端返回的文本
			// On failure show a fixed message and clear the fields without reflecting server text
			setUsername("");
			setPassword("");
			setTotpCode("");
			setPasskeyAssertion(null);
			setError(describeLoginError(caught, t));
			setSubmitting(false);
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
			const assertion: Record<string, unknown> = {
				id: credential.id,
				rawId: arrayBufferToBase64Url(credential.rawId),
				type: credential.type,
				response: {
					clientDataJSON: arrayBufferToBase64Url(response.clientDataJSON),
					authenticatorData: arrayBufferToBase64Url(response.authenticatorData),
					signature: arrayBufferToBase64Url(response.signature),
					userHandle: response.userHandle
						? arrayBufferToBase64Url(response.userHandle)
						: null,
				},
			};
			setPasskeyAssertion(assertion);
			setVerifyingPasskey(false);
			if (!methods.require_password && !methods.require_totp) {
				await submitLogin({ passkey: assertion });
			}
		} catch {
			setError(t("lanx.login.errors.passkeyFailed"));
			setVerifyingPasskey(false);
		}
	};

	const handleSubmit = async (event: FormEvent<HTMLFormElement>) => {
		event.preventDefault();
		if (submitting || verifyingPasskey) return;
		if (
			methods.require_password &&
			(username.length === 0 || password.length === 0)
		) {
			setError(t("lanx.login.errors.invalidCredentials"));
			return;
		}
		if (methods.require_totp && totpCode.trim().length !== 6) {
			setError(t("lanx.login.errors.totpRequired"));
			return;
		}
		if (methods.require_passkey && !passkeyAssertion) {
			setError(t("lanx.login.errors.passkeyRequired"));
			return;
		}
		const payload: LoginPayload = {};
		if (methods.require_password) {
			payload.username = username;
			payload.password = password;
		}
		if (methods.require_totp) {
			payload.totp_code = totpCode.trim();
		}
		if (methods.require_passkey && passkeyAssertion) {
			payload.passkey = passkeyAssertion;
		}
		await submitLogin(payload);
	};

	return (
		<div className="flex min-h-dvh w-full flex-col items-center justify-center bg-background px-4 py-10">
			<main className="flex w-full max-w-sm flex-col items-center justify-center">
				<form
					className="flex w-full flex-col items-start gap-4"
					onSubmit={handleSubmit}
					noValidate
				>
					<section className="flex w-full flex-col items-start gap-2">
						<p className="text-base font-semibold">{t("lanx.login.title")}</p>
						<p className="text-muted-foreground text-xs leading-relaxed">
							{t("lanx.login.subtitle")}
						</p>
						{error && (
							<p className="text-sm font-semibold text-red-500" role="alert">
								{error}
							</p>
						)}
					</section>
					{methods.require_password && (
						<>
							<label
								className="flex w-full flex-col items-start gap-1 text-xs font-medium"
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
									className="h-9 w-full rounded-[5px] border border-stone-300 bg-transparent px-2 text-sm font-normal outline-none transition-colors placeholder:text-muted-foreground focus:border-stone-500 dark:border-stone-800 dark:focus:border-stone-500"
								/>
							</label>
							<label
								className="flex w-full flex-col items-start gap-1 text-xs font-medium"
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
									className="h-9 w-full rounded-[5px] border border-stone-300 bg-transparent px-2 text-sm font-normal outline-none transition-colors placeholder:text-muted-foreground focus:border-stone-500 dark:border-stone-800 dark:focus:border-stone-500"
								/>
							</label>
						</>
					)}
					{methods.require_totp && (
						<label
							className="flex w-full flex-col items-start gap-1 text-xs font-medium"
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
								className="h-9 w-full rounded-[5px] border border-stone-300 bg-transparent px-2 text-sm font-normal outline-none transition-colors placeholder:text-muted-foreground focus:border-stone-500 dark:border-stone-800 dark:focus:border-stone-500"
							/>
						</label>
					)}
					{methods.require_passkey && (
						<div className="flex w-full flex-col items-start gap-1 text-xs font-medium">
							<span>{t("lanx.login.passkeyLabel")}</span>
							<button
								type="button"
								onClick={() => void handlePasskeyVerify()}
								disabled={verifyingPasskey || submitting}
								className="flex h-9 w-full cursor-pointer items-center justify-center gap-2 rounded-[5px] border border-stone-300 bg-transparent px-3 text-sm font-medium transition-colors hover:bg-stone-100 disabled:cursor-wait disabled:opacity-50 dark:border-stone-800 dark:hover:bg-stone-900"
							>
								{verifyingPasskey
									? t("lanx.login.passkeyVerifying")
									: passkeyAssertion
										? t("lanx.login.passkeyVerified")
										: t("lanx.login.passkeyButton")}
							</button>
						</div>
					)}
					{(methods.require_password || methods.require_totp) && (
						<button
							type="submit"
							className="flex w-fit cursor-pointer items-center gap-1 rounded-[8px] border border-stone-300 bg-card px-2 py-1 font-semibold text-card-foreground text-sm shadow-lg shadow-stone-200/50 transition-all hover:brightness-95 disabled:cursor-wait disabled:opacity-50 dark:border-stone-800 dark:shadow-none"
							disabled={submitting}
						>
							{submitting ? t("lanx.login.submitting") : t("lanx.login.submit")}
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
