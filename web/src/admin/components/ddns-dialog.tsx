// DDNS 配置弹窗：DDNS 表单布局，按 provider 展示凭据与 webhook 字段
// DDNS profile dialog: DDNS form layout showing credential and webhook fields by provider

import { useEffect, useState } from "react";
import { toast } from "sonner";
import {
	getAdminAgentDetail,
	updateAgentDdnsBinding,
} from "@/admin/api/agents";
import { saveDdnsProfile } from "@/admin/api/ddns";
import { fetchNotificationGroups } from "@/admin/api/notifications";
import { adminErrorMessage } from "@/admin/lib/errors";
import { useAdminTranslation } from "@/admin/lib/use-admin-translation";
import { hasControlCharacter, utf8ByteLength } from "@/admin/lib/validation";
import type {
	AdminAgent,
	AdminAgentInterface,
	DdnsProfile,
	DdnsProfileInput,
	NotificationGroup,
} from "@/admin/types/admin";
import {
	type DdnsFieldErrors as FieldErrors,
	formatDdnsProviderLabel,
	isSelectableInterfaceAddress,
	isValidBodyJson,
	isValidDdnsDomain,
	isValidHeadersJson,
	isValidWebhookUrl,
	MAX_DOMAINS,
	MAX_NAME_LENGTH,
	NO_GROUP_VALUE,
	splitDomains,
	UNBOUND_AGENT_VALUE,
} from "./ddns/helpers";
import { WebhookFields } from "./ddns/WebhookFields";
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

export {
	DDNS_METHOD_OPTIONS,
	DDNS_REQUEST_TYPE_OPTIONS,
	formatDdnsProviderLabel,
	isSelectableInterfaceAddress,
	isValidDdnsDomain,
	isValidWebhookUrl,
	splitDomains,
	webhookRequestBodyExample,
	webhookURLExample,
} from "./ddns/helpers";

export function DdnsDialog({
	profile,
	providers,
	agents = [],
	onSaved,
}: {
	profile?: DdnsProfile;
	providers: string[];
	agents?: AdminAgent[];
	onSaved: () => void;
}) {
	const { t } = useAdminTranslation();
	const [open, setOpen] = useState(false);
	const [name, setName] = useState("");
	const [provider, setProvider] = useState("cloudflare");
	const [domainsText, setDomainsText] = useState("");
	const [enableIPv4, setEnableIPv4] = useState(false);
	const [enableIPv6, setEnableIPv6] = useState(false);
	const [maxRetries, setMaxRetries] = useState("3");
	const [accessId, setAccessId] = useState("");
	const [accessSecret, setAccessSecret] = useState("");
	const [secretFocused, setSecretFocused] = useState(false);
	const [webhookUrl, setWebhookUrl] = useState("");
	const [webhookMethod, setWebhookMethod] = useState("1");
	const [webhookRequestType, setWebhookRequestType] = useState("1");
	const [webhookHeaders, setWebhookHeaders] = useState("");
	const [webhookRequestBody, setWebhookRequestBody] = useState("");
	const [boundAgentId, setBoundAgentId] = useState<string>(UNBOUND_AGENT_VALUE);
	const [ipv4Source, setIpv4Source] = useState("egress");
	const [ipv4Interface, setIpv4Interface] = useState("");
	const [ipv4Match, setIpv4Match] = useState("");
	const [ipv6Source, setIpv6Source] = useState("egress");
	const [ipv6Interface, setIpv6Interface] = useState("");
	const [ipv6Match, setIpv6Match] = useState("");
	const [notifySuccessGroupId, setNotifySuccessGroupId] =
		useState(NO_GROUP_VALUE);
	const [notifyFailureGroupId, setNotifyFailureGroupId] =
		useState(NO_GROUP_VALUE);
	const [groups, setGroups] = useState<NotificationGroup[]>([]);
	const [interfaces, setInterfaces] = useState<AdminAgentInterface[]>([]);
	const [errors, setErrors] = useState<FieldErrors>({});
	const [generalError, setGeneralError] = useState<string | null>(null);
	const [submitting, setSubmitting] = useState(false);

	const resetFromProfile = () => {
		setName(profile?.name ?? "");
		setProvider(
			profile?.provider ??
				(providers.includes("cloudflare")
					? "cloudflare"
					: (providers[0] ?? "webhook")),
		);
		setDomainsText((profile?.domains ?? []).join("\n"));
		setIpv4Source(profile?.ipv4_source ?? "egress");
		setIpv4Interface(profile?.ipv4_interface ?? "");
		setIpv4Match(profile?.ipv4_match ?? "");
		setIpv6Source(profile?.ipv6_source ?? "egress");
		setIpv6Interface(profile?.ipv6_interface ?? "");
		setIpv6Match(profile?.ipv6_match ?? "");
		setNotifySuccessGroupId(profile?.notify_success_group_id || NO_GROUP_VALUE);
		setNotifyFailureGroupId(profile?.notify_failure_group_id || NO_GROUP_VALUE);
		setEnableIPv4(profile?.enable_ipv4 ?? true);
		setEnableIPv6(profile?.enable_ipv6 ?? false);
		setMaxRetries(String(profile?.max_retries ?? 3));
		setAccessId(profile?.access_id ?? "");
		setAccessSecret("");
		setSecretFocused(false);
		setWebhookUrl("");
		setWebhookMethod(String(profile?.webhook_method ?? 1));
		setWebhookRequestType(String(profile?.webhook_request_type ?? 1));
		setWebhookHeaders("");
		setWebhookRequestBody("");
		setBoundAgentId(
			profile
				? (agents.find((agent) => agent.ddns_profiles?.includes(profile.id))
						?.agent_id ?? UNBOUND_AGENT_VALUE)
				: UNBOUND_AGENT_VALUE,
		);
		setErrors({});
		setGeneralError(null);
	};

	useEffect(() => {
		if (!open) return;
		let cancelled = false;
		fetchNotificationGroups()
			.then((items) => {
				if (!cancelled) setGroups(items);
			})
			.catch(() => {
				if (!cancelled) setGroups([]);
			});
		return () => {
			cancelled = true;
		};
	}, [open]);

	useEffect(() => {
		if (!open || boundAgentId === UNBOUND_AGENT_VALUE) {
			setInterfaces([]);
			return;
		}
		let cancelled = false;
		getAdminAgentDetail(boundAgentId)
			.then((detail) => {
				if (!cancelled) setInterfaces(detail?.interfaces ?? []);
			})
			.catch(() => {
				if (!cancelled) setInterfaces([]);
			});
		return () => {
			cancelled = true;
		};
	}, [open, boundAgentId]);

	const needsAccessId = provider === "tencentcloud" || provider === "webhook";
	const needsWebhook = provider === "webhook";
	const keepHint = t("DDNSForm.KeepSavedValue");
	const idSuffix = profile?.id ?? "new";
	const providerOptions = providers.includes(provider)
		? providers
		: [...providers, provider];
	const accessIdLabel =
		provider === "tencentcloud"
			? "SecretId"
			: provider === "webhook"
				? t("DDNSForm.WebhookAccessIdLabel")
				: `${t("Credential")} 1`;
	const accessIdPlaceholder =
		provider === "tencentcloud"
			? t("DDNSForm.TencentSecretIdPlaceholder")
			: "example-id";
	const accessIdHint =
		provider === "webhook" ? t("DDNSForm.WebhookAccessIdHint") : undefined;
	const accessSecretLabel =
		provider === "cloudflare"
			? "API Token"
			: provider === "tencentcloud"
				? "SecretKey"
				: provider === "he"
					? "DDNS Key"
					: provider === "webhook"
						? t("DDNSForm.WebhookAccessSecretLabel")
						: `${t("Credential")} 2`;
	const accessSecretPlaceholder = profile
		? secretFocused
			? ""
			: "********"
		: provider === "cloudflare"
			? t("DDNSForm.CloudflareTokenPlaceholder")
			: provider === "tencentcloud"
				? t("DDNSForm.TencentSecretKeyPlaceholder")
				: provider === "he"
					? t("DDNSForm.HeKeyPlaceholder")
					: "example-secret";
	const accessSecretHint =
		provider === "webhook" ? t("DDNSForm.WebhookAccessSecretHint") : undefined;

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
				ipv4_source: ipv4Source,
				ipv4_interface: ipv4Source === "interface" ? ipv4Interface : "",
				ipv4_match: ipv4Source === "interface" ? ipv4Match.trim() : "",
				ipv6_source: ipv6Source,
				ipv6_interface: ipv6Source === "interface" ? ipv6Interface : "",
				ipv6_match: ipv6Source === "interface" ? ipv6Match.trim() : "",
				notify_success_group_id:
					notifySuccessGroupId === NO_GROUP_VALUE ? "" : notifySuccessGroupId,
				notify_failure_group_id:
					notifyFailureGroupId === NO_GROUP_VALUE ? "" : notifyFailureGroupId,
			};
			const saved = await saveDdnsProfile(input);
			const savedId = saved?.id ?? profile?.id;
			if (savedId && agents.length > 0) {
				const selectedId =
					boundAgentId === UNBOUND_AGENT_VALUE ? null : boundAgentId;
				const updates: Promise<void>[] = [];
				for (const agent of agents) {
					const current = agent.ddns_profiles ?? [];
					const wasBound = current.includes(savedId);
					const shouldBind = selectedId === agent.agent_id;
					if (wasBound === shouldBind) continue;
					const nextProfiles = shouldBind
						? [...current, savedId]
						: current.filter((id) => id !== savedId);
					updates.push(updateAgentDdnsBinding(agent.agent_id, nextProfiles));
				}
				if (updates.length > 0) {
					await Promise.all(updates);
				}
			}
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
							className="space-y-3 my-2"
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
							<div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
								<Field label={t("Provider")} error={errors.provider}>
									<Select value={provider} onValueChange={setProvider}>
										<SelectTrigger data-testid="admin-ddns-provider">
											<SelectValue placeholder={t("DDNSForm.SelectProvider")} />
										</SelectTrigger>
										<SelectContent>
											{providerOptions.map((option) => (
												<SelectItem key={option} value={option}>
													{formatDdnsProviderLabel(option, t)}
												</SelectItem>
											))}
										</SelectContent>
									</Select>
								</Field>
							</div>
							<Field
								label={t("Domains")}
								description={t("DDNSForm.DomainsHint")}
								error={errors.domains}
								htmlFor={`ddns-domains-${idSuffix}`}
							>
								<Textarea
									id={`ddns-domains-${idSuffix}`}
									className="resize-y"
									rows={3}
									placeholder={"www.example.com\nhome.example.com"}
									value={domainsText}
									onChange={(event) => setDomainsText(event.target.value)}
								/>
							</Field>
							{needsAccessId && (
								<Field
									label={accessIdLabel}
									description={accessIdHint}
									error={errors.accessId}
									htmlFor={`ddns-access-id-${idSuffix}`}
								>
									<Input
										id={`ddns-access-id-${idSuffix}`}
										placeholder={accessIdPlaceholder}
										value={accessId}
										onChange={(event) => setAccessId(event.target.value)}
									/>
								</Field>
							)}
							<Field
								label={accessSecretLabel}
								description={accessSecretHint}
								error={errors.accessSecret}
								htmlFor={`ddns-access-secret-${idSuffix}`}
							>
								<Input
									id={`ddns-access-secret-${idSuffix}`}
									type="password"
									autoComplete="off"
									placeholder={accessSecretPlaceholder}
									value={accessSecret}
									onFocus={() => setSecretFocused(true)}
									onBlur={() => setSecretFocused(false)}
									onChange={(event) => setAccessSecret(event.target.value)}
								/>
							</Field>
							{needsWebhook && (
								<WebhookFields
									idSuffix={idSuffix}
									isEditing={Boolean(profile)}
									keepHint={keepHint}
									errors={errors}
									webhookUrl={webhookUrl}
									setWebhookUrl={setWebhookUrl}
									webhookMethod={webhookMethod}
									setWebhookMethod={setWebhookMethod}
									webhookRequestType={webhookRequestType}
									setWebhookRequestType={setWebhookRequestType}
									webhookHeaders={webhookHeaders}
									setWebhookHeaders={setWebhookHeaders}
									webhookRequestBody={webhookRequestBody}
									setWebhookRequestBody={setWebhookRequestBody}
								/>
							)}
							{agents.length > 0 && (
								<Field
									label={t("DDNSForm.BoundAgents")}
									description={t("DDNSForm.BoundAgentsHint")}
								>
									<Select value={boundAgentId} onValueChange={setBoundAgentId}>
										<SelectTrigger
											data-testid={`admin-ddns-agents-${idSuffix}`}
										>
											<SelectValue placeholder={t("DDNSForm.SelectAgents")} />
										</SelectTrigger>
										<SelectContent>
											<SelectItem value={UNBOUND_AGENT_VALUE}>
												{t("DDNSForm.NoAgentBound")}
											</SelectItem>
											{agents.map((agent) => (
												<SelectItem key={agent.agent_id} value={agent.agent_id}>
													{agent.display_name ||
														agent.hostname ||
														agent.agent_id}
												</SelectItem>
											))}
										</SelectContent>
									</Select>
								</Field>
							)}
							{[
								{
									key: "ipv4",
									label: "IPv4",
									enabled: enableIPv4,
									setEnabled: setEnableIPv4,
									source: ipv4Source,
									setSource: setIpv4Source,
									iface: ipv4Interface,
									setIface: setIpv4Interface,
									match: ipv4Match,
									setMatch: setIpv4Match,
								},
								{
									key: "ipv6",
									label: "IPv6",
									enabled: enableIPv6,
									setEnabled: setEnableIPv6,
									source: ipv6Source,
									setSource: setIpv6Source,
									iface: ipv6Interface,
									setIface: setIpv6Interface,
									match: ipv6Match,
									setMatch: setIpv6Match,
								},
							].map((section) => {
								const selectedIface = interfaces.find(
									(item) => item.name === section.iface,
								);
								const previewIps = selectedIface
									? (section.key === "ipv4"
											? selectedIface.ipv4_addrs
											: selectedIface.ipv6_addrs
										).filter((address) =>
											isSelectableInterfaceAddress(
												address,
												section.key === "ipv4" ? "ipv4" : "ipv6",
											),
										)
									: [];
								return (
									<div
										key={section.key}
										className="space-y-2 rounded-md border p-3"
									>
										<div className="flex items-center gap-2">
											<Checkbox
												id={`ddns-${section.key}-${idSuffix}`}
												checked={section.enabled}
												onCheckedChange={(checked) =>
													section.setEnabled(checked === true)
												}
											/>
											<Label
												htmlFor={`ddns-${section.key}-${idSuffix}`}
												className="text-sm"
											>
												{`${t("Enable")} ${section.label}`}
											</Label>
										</div>
										{section.enabled && (
											<div
												className={
													section.source === "interface"
														? "grid grid-cols-1 sm:grid-cols-2 gap-3"
														: "grid grid-cols-1 gap-3"
												}
											>
												<Field label={t("DDNSForm.IPSource")}>
													<Select
														value={section.source}
														onValueChange={section.setSource}
													>
														<SelectTrigger
															data-testid={`admin-ddns-${section.key}-source`}
														>
															<SelectValue />
														</SelectTrigger>
														<SelectContent>
															<SelectItem value="egress">
																{t("DDNSForm.IPSourceEgress")}
															</SelectItem>
															<SelectItem value="interface">
																{t("DDNSForm.IPSourceInterface")}
															</SelectItem>
														</SelectContent>
													</Select>
												</Field>
												{section.source === "interface" && (
													<Field
														label={t("DDNSForm.NetworkInterface")}
														description={
															previewIps.length > 0
																? `${t("DDNSForm.CurrentIP")}: ${previewIps.join(", ")}`
																: boundAgentId === UNBOUND_AGENT_VALUE
																	? t("DDNSForm.SelectNodeFirst")
																	: undefined
														}
													>
														<Select
															value={section.iface}
															onValueChange={section.setIface}
														>
															<SelectTrigger
																data-testid={`admin-ddns-${section.key}-interface`}
															>
																<SelectValue
																	placeholder={t("DDNSForm.SelectInterface")}
																/>
															</SelectTrigger>
															<SelectContent>
																{interfaces.map((item) => (
																	<SelectItem key={item.name} value={item.name}>
																		{item.name}
																	</SelectItem>
																))}
															</SelectContent>
														</Select>
													</Field>
												)}
												{section.source === "interface" && (
													<div className="sm:col-span-2">
														<Field
															label={t("DDNSForm.IPMatch")}
															description={t("DDNSForm.IPMatchHint")}
															htmlFor={`ddns-${section.key}-match-${idSuffix}`}
														>
															<Input
																id={`ddns-${section.key}-match-${idSuffix}`}
																data-testid={`admin-ddns-${section.key}-match`}
																placeholder="@1"
																value={section.match}
																onChange={(event) =>
																	section.setMatch(event.target.value)
																}
															/>
														</Field>
													</div>
												)}
											</div>
										)}
									</div>
								);
							})}
							<p className="text-xs text-muted-foreground">
								{t("DDNSForm.IPVersionHint")}
							</p>
							<div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
								<Field label={t("DDNSForm.NotifyOnSuccess")}>
									<Select
										value={notifySuccessGroupId}
										onValueChange={setNotifySuccessGroupId}
									>
										<SelectTrigger data-testid="admin-ddns-notify-success-group">
											<SelectValue />
										</SelectTrigger>
										<SelectContent>
											<SelectItem value={NO_GROUP_VALUE}>
												{t("DDNSForm.NoNotifyGroup")}
											</SelectItem>
											{groups.map((group) => (
												<SelectItem key={group.id} value={group.id}>
													{group.name}
												</SelectItem>
											))}
										</SelectContent>
									</Select>
								</Field>
								<Field label={t("DDNSForm.NotifyOnFailure")}>
									<Select
										value={notifyFailureGroupId}
										onValueChange={setNotifyFailureGroupId}
									>
										<SelectTrigger data-testid="admin-ddns-notify-failure-group">
											<SelectValue />
										</SelectTrigger>
										<SelectContent>
											<SelectItem value={NO_GROUP_VALUE}>
												{t("DDNSForm.NoNotifyGroup")}
											</SelectItem>
											{groups.map((group) => (
												<SelectItem key={group.id} value={group.id}>
													{group.name}
												</SelectItem>
											))}
										</SelectContent>
									</Select>
								</Field>
							</div>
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
									{t("Save")}
								</Button>
							</DialogFooter>
						</form>
					</div>
				</ScrollArea>
			</DialogContent>
		</Dialog>
	);
}
