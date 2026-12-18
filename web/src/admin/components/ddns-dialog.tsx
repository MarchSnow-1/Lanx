// DDNS 配置弹窗：DDNS 表单布局，按 provider 展示凭据与 webhook 字段
// DDNS profile dialog: DDNS form layout showing credential and webhook fields by provider

import { useState } from "react";
import { toast } from "sonner";
import { saveDdnsProfile } from "@/admin/api/ddns";
import { adminErrorMessage } from "@/admin/lib/errors";
import { useAdminTranslation } from "@/admin/lib/use-admin-translation";
import { hasControlCharacter, utf8ByteLength } from "@/admin/lib/validation";
import type { DdnsProfile, DdnsProfileInput } from "@/admin/types/admin";
import { Field } from "./field";
import { Button } from "./ui/button";
import { Checkbox } from "./ui/checkbox";
import {
	Dialog,
	DialogClose,
	DialogContent,
	DialogDescription,
	DialogFooter,
	DialogHeader,
	DialogTitle,
	DialogTrigger,
} from "./ui/dialog";
import { Input } from "./ui/input";
import { Label } from "./ui/label";
import { ScrollArea } from "./ui/scroll-area";
import {
	Select,
	SelectContent,
	SelectItem,
	SelectTrigger,
	SelectValue,
} from "./ui/select";
import { Textarea } from "./ui/textarea";
import { IconButton } from "./xui/icon-button";

export const webhookURLExample =
	"https://ddns.example.com/update?hostname=#domain#&type=#record#&ip=#ip#";

export const webhookRequestBodyExample = `{
  "ip": "#ip#",
  "domain": "#domain#"
}`;

export const DDNS_METHOD_OPTIONS = [
	{ value: "1", label: "GET" },
	{ value: "2", label: "POST" },
	{ value: "3", label: "PATCH" },
	{ value: "4", label: "DELETE" },
	{ value: "5", label: "PUT" },
];

export const DDNS_REQUEST_TYPE_OPTIONS = [
	{ value: "1", label: "JSON" },
	{ value: "2", label: "Form" },
];

const MAX_NAME_LENGTH = 128;
const MAX_DOMAINS = 256;

// 按逗号或换行拆分域名列表并去掉空白项
// Split the comma or newline separated domain list and drop empty entries
export function splitDomains(value: string): string[] {
	return value
		.split(/[,\n]+/)
		.map((domain) => domain.trim())
		.filter(Boolean);
}

// 判断前端输入是否像合法域名，国际化域名交给服务端做 IDNA 转换
// Check whether frontend input looks like a domain; the server converts internationalised domains with IDNA
export function isValidDdnsDomain(value: string): boolean {
	const trimmed = value.trim().replace(/\.$/, "");
	if (!trimmed || trimmed.length > 253) return false;
	return trimmed.split(".").every((label) => {
		if (!label || label.length > 63) return false;
		if (label.startsWith("-") || label.endsWith("-")) return false;
		return /^[A-Za-z0-9\u00a1-\uffff-]+$/.test(label);
	});
}

// 判断 webhook 地址是否为不带用户信息的 HTTP(S) 地址
// Check whether a webhook URL is an HTTP(S) URL without user information
export function isValidWebhookUrl(value: string): boolean {
	const trimmed = value.trim();
	if (
		!trimmed ||
		hasControlCharacter(trimmed) ||
		/\s/.test(trimmed) ||
		!(trimmed.startsWith("http://") || trimmed.startsWith("https://"))
	) {
		return false;
	}
	try {
		const parsed = new URL(trimmed.replace(/#/g, "%23"));
		return (
			(parsed.protocol === "http:" || parsed.protocol === "https:") &&
			!parsed.username &&
			!parsed.password
		);
	} catch {
		return false;
	}
}

function parseJsonObject(value: string): Record<string, unknown> | null {
	try {
		const parsed: unknown = JSON.parse(value);
		if (
			typeof parsed !== "object" ||
			parsed === null ||
			Array.isArray(parsed)
		) {
			return null;
		}
		return parsed as Record<string, unknown>;
	} catch {
		return null;
	}
}

function isValidHeadersJson(value: string): boolean {
	const parsed = parseJsonObject(value);
	if (!parsed) return false;
	if (Object.keys(parsed).length > 64) return false;
	return Object.entries(parsed).every(
		([name, headerValue]) =>
			name.length > 0 &&
			name.length <= 128 &&
			/^[!#$%&'*+\-.^_`|~0-9A-Za-z]+$/.test(name) &&
			typeof headerValue === "string" &&
			headerValue.length <= 2048 &&
			!headerValue.includes("\r") &&
			!headerValue.includes("\n") &&
			!headerValue.includes("\0"),
	);
}

function isValidBodyJson(value: string, requestType: number): boolean {
	const parsed = parseJsonObject(value);
	if (!parsed) return false;
	if (requestType !== 2) return true;
	if (Object.keys(parsed).length > 64) return false;
	return Object.values(parsed).every(
		(entry) => typeof entry === "string" && entry.length <= 2048,
	);
}

interface FieldErrors {
	name?: string;
	provider?: string;
	domains?: string;
	maxRetries?: string;
	accessId?: string;
	accessSecret?: string;
	webhookUrl?: string;
	webhookHeaders?: string;
	webhookRequestBody?: string;
}

export function DdnsDialog({
	profile,
	providers,
	onSaved,
}: {
	profile?: DdnsProfile;
	providers: string[];
	onSaved: () => void;
}) {
	const { t } = useAdminTranslation();
	const [open, setOpen] = useState(false);
	const [name, setName] = useState("");
	const [provider, setProvider] = useState("dummy");
	const [domainsText, setDomainsText] = useState("");
	const [enableIPv4, setEnableIPv4] = useState(false);
	const [enableIPv6, setEnableIPv6] = useState(false);
	const [maxRetries, setMaxRetries] = useState("3");
	const [accessId, setAccessId] = useState("");
	const [accessSecret, setAccessSecret] = useState("");
	const [webhookUrl, setWebhookUrl] = useState("");
	const [webhookMethod, setWebhookMethod] = useState("1");
	const [webhookRequestType, setWebhookRequestType] = useState("1");
	const [webhookHeaders, setWebhookHeaders] = useState("");
	const [webhookRequestBody, setWebhookRequestBody] = useState("");
	const [errors, setErrors] = useState<FieldErrors>({});
	const [generalError, setGeneralError] = useState<string | null>(null);
	const [submitting, setSubmitting] = useState(false);

	const resetFromProfile = () => {
		setName(profile?.name ?? "");
		setProvider(
			profile?.provider ??
				(providers.includes("dummy") ? "dummy" : (providers[0] ?? "dummy")),
		);
		setDomainsText((profile?.domains ?? []).join(", "));
		setEnableIPv4(profile?.enable_ipv4 ?? false);
		setEnableIPv6(profile?.enable_ipv6 ?? false);
		setMaxRetries(String(profile?.max_retries ?? 3));
		setAccessId(profile?.access_id ?? "");
		setAccessSecret("");
		setWebhookUrl("");
		setWebhookMethod(String(profile?.webhook_method ?? 1));
		setWebhookRequestType(String(profile?.webhook_request_type ?? 1));
		setWebhookHeaders("");
		setWebhookRequestBody("");
		setErrors({});
		setGeneralError(null);
	};

	const needsAccessId = provider === "tencentcloud" || provider === "webhook";
	const needsAccessSecret = provider !== "dummy";
	const needsWebhook = provider === "webhook";
	const keepHint = t("DDNSForm.KeepSavedValue");
	const idSuffix = profile?.id ?? "new";
	const providerOptions = providers.includes(provider)
		? providers
		: [...providers, provider];

	const handleSubmit = async (event: React.FormEvent<HTMLFormElement>) => {
		event.preventDefault();
		if (submitting) return;
		const nextErrors: FieldErrors = {};
		const trimmedName = name.trim();
		const domains = splitDomains(domainsText);
		const retries = Number(maxRetries);
		const method = Number(webhookMethod);
		const requestType = Number(webhookRequestType);
		if (!trimmedName) {
			nextErrors.name = t("Admin.NameRequired");
		} else if (
			utf8ByteLength(trimmedName) > MAX_NAME_LENGTH ||
			hasControlCharacter(trimmedName)
		) {
			nextErrors.name = t("Validation.InvalidForm");
		}
		if (!provider) nextErrors.provider = t("Validation.InvalidForm");
		if (
			domains.length > MAX_DOMAINS ||
			domains.some((domain) => !isValidDdnsDomain(domain))
		) {
			nextErrors.domains = t("Admin.InvalidDomains");
		}
		if (!Number.isInteger(retries) || retries < 1 || retries > 10) {
			nextErrors.maxRetries = t("Admin.InvalidMaxRetries");
		}
		if (provider === "tencentcloud" && !accessId.trim()) {
			nextErrors.accessId = t("Admin.CredentialRequired");
		}
		if (
			(provider === "cloudflare" ||
				provider === "tencentcloud" ||
				provider === "he") &&
			!profile &&
			!accessSecret
		) {
			nextErrors.accessSecret = t("Admin.CredentialRequired");
		}
		if (needsWebhook) {
			const trimmedUrl = webhookUrl.trim();
			if (!trimmedUrl && !profile) {
				nextErrors.webhookUrl = t("Admin.WebhookURLRequired");
			} else if (trimmedUrl && !isValidWebhookUrl(trimmedUrl)) {
				nextErrors.webhookUrl = t("Admin.InvalidURL");
			}
			if (webhookHeaders.trim() && !isValidHeadersJson(webhookHeaders)) {
				nextErrors.webhookHeaders = t("Admin.InvalidWebhookJSON");
			}
			if (
				webhookRequestBody.trim() &&
				!isValidBodyJson(webhookRequestBody, requestType)
			) {
				nextErrors.webhookRequestBody = t("Admin.InvalidWebhookJSON");
			}
		}
		setErrors(nextErrors);
		if (Object.keys(nextErrors).length > 0) return;
		setSubmitting(true);
		setGeneralError(null);
		try {
			const input: DdnsProfileInput = {
				...(profile?.id ? { id: profile.id } : {}),
				name: trimmedName,
				provider,
				enable_ipv4: enableIPv4,
				enable_ipv6: enableIPv6,
				max_retries: retries,
				domains,
				access_id: accessId,
				access_secret: accessSecret,
				webhook_url: webhookUrl.trim(),
				webhook_method: method,
				webhook_request_type: requestType,
				webhook_request_body: webhookRequestBody,
				webhook_headers: webhookHeaders,
			};
			await saveDdnsProfile(input);
		} catch (caught) {
			setGeneralError(adminErrorMessage(caught));
			setSubmitting(false);
			return;
		}
		setSubmitting(false);
		setOpen(false);
		toast(t("Success"));
		onSaved();
	};

	return (
		<Dialog
			open={open}
			onOpenChange={(next) => {
				if (next) resetFromProfile();
				setOpen(next);
			}}
		>
			<DialogTrigger asChild>
				{profile ? (
					<IconButton
						variant="outline"
						icon="edit"
						data-testid={`admin-ddns-edit-${profile.id}`}
					/>
				) : (
					<IconButton icon="plus" data-testid="admin-ddns-create" />
				)}
			</DialogTrigger>
			<DialogContent className="sm:max-w-xl">
				<ScrollArea className="max-h-[calc(100dvh-5rem)] p-3">
					<div className="items-center mx-1">
						<DialogHeader>
							<DialogTitle>
								{profile ? t("EditDDNS") : t("CreateDDNS")}
							</DialogTitle>
							<DialogDescription />
						</DialogHeader>
						<form
							onSubmit={handleSubmit}
							noValidate
							className="space-y-2 my-2"
							data-testid="admin-ddns-dialog"
						>
							<Field
								label={t("Name")}
								error={errors.name}
								htmlFor={`ddns-name-${idSuffix}`}
							>
								<Input
									id={`ddns-name-${idSuffix}`}
									placeholder="Example DDNS"
									value={name}
									onChange={(event) => setName(event.target.value)}
								/>
							</Field>
							<Field label={t("Provider")} error={errors.provider}>
								<Select value={provider} onValueChange={setProvider}>
									<SelectTrigger data-testid="admin-ddns-provider">
										<SelectValue placeholder={t("DDNSForm.SelectProvider")} />
									</SelectTrigger>
									<SelectContent>
										{providerOptions.map((option) => (
											<SelectItem key={option} value={option}>
												{option}
											</SelectItem>
										))}
									</SelectContent>
								</Select>
							</Field>
							<Field
								label={`${t("Domains")}${t("SeparateWithComma")}`}
								error={errors.domains}
								htmlFor={`ddns-domains-${idSuffix}`}
							>
								<Input
									id={`ddns-domains-${idSuffix}`}
									placeholder="www.example.com"
									value={domainsText}
									onChange={(event) => setDomainsText(event.target.value)}
								/>
							</Field>
							{needsAccessId && (
								<Field
									label={`${t("Credential")} 1`}
									description={t("DDNSForm.CredentialIDHint")}
									error={errors.accessId}
									htmlFor={`ddns-access-id-${idSuffix}`}
								>
									<Input
										id={`ddns-access-id-${idSuffix}`}
										placeholder="example-id"
										value={accessId}
										onChange={(event) => setAccessId(event.target.value)}
									/>
								</Field>
							)}
							{needsAccessSecret && (
								<Field
									label={`${t("Credential")} 2`}
									description={t("DDNSForm.CredentialSecretHint")}
									error={errors.accessSecret}
									htmlFor={`ddns-access-secret-${idSuffix}`}
								>
									<Input
										id={`ddns-access-secret-${idSuffix}`}
										placeholder={profile ? keepHint : "example-secret"}
										value={accessSecret}
										onChange={(event) => setAccessSecret(event.target.value)}
									/>
								</Field>
							)}
							<Field
								label={t("MaximumRetryAttempts")}
								description={t("DDNSForm.MaxRetriesHint")}
								error={errors.maxRetries}
								htmlFor={`ddns-max-retries-${idSuffix}`}
							>
								<Input
									id={`ddns-max-retries-${idSuffix}`}
									type="number"
									min={1}
									max={10}
									placeholder="3"
									value={maxRetries}
									onChange={(event) => setMaxRetries(event.target.value)}
								/>
							</Field>
							{needsWebhook && (
								<>
									<Field
										label="Webhook URL"
										description={t("DDNSForm.WebhookURLHint")}
										error={errors.webhookUrl}
										htmlFor={`ddns-webhook-url-${idSuffix}`}
									>
										<Input
											id={`ddns-webhook-url-${idSuffix}`}
											placeholder={profile ? keepHint : webhookURLExample}
											value={webhookUrl}
											onChange={(event) => setWebhookUrl(event.target.value)}
										/>
									</Field>
									<Field label={`Webhook ${t("RequestMethod")}`}>
										<Select
											value={webhookMethod}
											onValueChange={setWebhookMethod}
										>
											<SelectTrigger data-testid="admin-ddns-webhook-method">
												<SelectValue
													placeholder={t("DDNSForm.SelectRequestMethod")}
												/>
											</SelectTrigger>
											<SelectContent>
												{DDNS_METHOD_OPTIONS.map((option) => (
													<SelectItem key={option.value} value={option.value}>
														{option.label}
													</SelectItem>
												))}
											</SelectContent>
										</Select>
									</Field>
									<Field label={`Webhook ${t("RequestType")}`}>
										<Select
											value={webhookRequestType}
											onValueChange={setWebhookRequestType}
										>
											<SelectTrigger data-testid="admin-ddns-webhook-request-type">
												<SelectValue
													placeholder={t("DDNSForm.SelectRequestType")}
												/>
											</SelectTrigger>
											<SelectContent>
												{DDNS_REQUEST_TYPE_OPTIONS.map((option) => (
													<SelectItem key={option.value} value={option.value}>
														{option.label}
													</SelectItem>
												))}
											</SelectContent>
										</Select>
									</Field>
									<Field
										label={`Webhook ${t("RequestHeader")}`}
										description={t("DDNSForm.HeadersHint")}
										error={errors.webhookHeaders}
										htmlFor={`ddns-webhook-headers-${idSuffix}`}
									>
										<Textarea
											id={`ddns-webhook-headers-${idSuffix}`}
											className="resize-y"
											placeholder={
												profile ? keepHint : '{"User-Agent":"Lanx-Server"}'
											}
											value={webhookHeaders}
											onChange={(event) =>
												setWebhookHeaders(event.target.value)
											}
										/>
									</Field>
									<Field
										label={`Webhook ${t("RequestBody")}`}
										description={t("DDNSForm.RequestBodyHint")}
										error={errors.webhookRequestBody}
										htmlFor={`ddns-webhook-body-${idSuffix}`}
									>
										<Textarea
											id={`ddns-webhook-body-${idSuffix}`}
											className="resize-y"
											placeholder={
												profile ? keepHint : webhookRequestBodyExample
											}
											value={webhookRequestBody}
											onChange={(event) =>
												setWebhookRequestBody(event.target.value)
											}
										/>
									</Field>
								</>
							)}
							<div className="flex items-center gap-2">
								<Checkbox
									id={`ddns-ipv4-${idSuffix}`}
									checked={enableIPv4}
									onCheckedChange={(checked) => setEnableIPv4(checked === true)}
								/>
								<Label htmlFor={`ddns-ipv4-${idSuffix}`} className="text-sm">
									{`${t("Enable")} IPv4`}
								</Label>
							</div>
							<div className="flex items-center gap-2">
								<Checkbox
									id={`ddns-ipv6-${idSuffix}`}
									checked={enableIPv6}
									onCheckedChange={(checked) => setEnableIPv6(checked === true)}
								/>
								<Label htmlFor={`ddns-ipv6-${idSuffix}`} className="text-sm">
									{`${t("Enable")} IPv6`}
								</Label>
							</div>
							<p className="text-sm text-muted-foreground">
								{t("DDNSForm.IPVersionHint")}
							</p>
							{generalError ? (
								<p
									role="alert"
									className="text-[0.8rem] font-medium text-destructive"
								>
									{generalError}
								</p>
							) : null}
							<DialogFooter className="justify-end">
								<DialogClose asChild>
									<Button
										type="button"
										className="my-2"
										variant="secondary"
										data-testid="admin-ddns-close"
									>
										{t("Close")}
									</Button>
								</DialogClose>
								<Button type="submit" className="my-2" disabled={submitting}>
									{t("Submit")}
								</Button>
							</DialogFooter>
						</form>
					</div>
				</ScrollArea>
			</DialogContent>
		</Dialog>
	);
}
