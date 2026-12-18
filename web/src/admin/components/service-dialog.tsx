// 服务监控配置弹窗：服务表单布局，字段包含 Lanx 支持的名称、类型、目标、间隔、超时与启用状态
// Service monitor dialog: service form layout with Lanx fields for name, kind, target, interval, timeout and enabled

import { useEffect, useState } from "react";
import { toast } from "sonner";
import { fetchAdminAgents } from "@/admin/api/agents";
import { fetchAdminGroups } from "@/admin/api/groups";
import { isServiceKind, saveAdminService } from "@/admin/api/services";
import { adminErrorMessage } from "@/admin/lib/errors";
import { useAdminTranslation } from "@/admin/lib/use-admin-translation";
import { hasControlCharacter, utf8ByteLength } from "@/admin/lib/validation";
import type { AdminService, ServiceKind } from "@/admin/types/admin";
import { Field } from "./field";
import { MultiSelect, type MultiSelectOption } from "./multi-select";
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
import { IconButton } from "./xui/icon-button";

const KIND_OPTIONS: { value: ServiceKind; label: string }[] = [
	{ value: "http", label: "HTTP" },
	{ value: "https", label: "HTTPS" },
	{ value: "tcp", label: "TCP" },
	{ value: "icmp", label: "ICMP" },
];

const TARGET_TEXT_KEYS: Record<
	ServiceKind,
	{ hint: string; placeholder: string }
> = {
	http: {
		hint: "Admin.ServiceTargetHintHttp",
		placeholder: "Admin.PlaceholderTargetHttp",
	},
	https: {
		hint: "Admin.ServiceTargetHintHttps",
		placeholder: "Admin.PlaceholderTargetHttps",
	},
	tcp: {
		hint: "Admin.ServiceTargetHintTcp",
		placeholder: "Admin.PlaceholderTargetTcp",
	},
	icmp: {
		hint: "Admin.ServiceTargetHintIcmp",
		placeholder: "Admin.PlaceholderTargetIcmp",
	},
};

// 按服务类型返回目标输入框的提示与占位翻译键
// Return the translation keys for the target hint and placeholder of a service kind
export function serviceTargetTextKeys(kind: ServiceKind): {
	hint: string;
	placeholder: string;
} {
	return TARGET_TEXT_KEYS[kind];
}

const MAX_NAME_LENGTH = 128;
const MAX_TARGET_LENGTH = 512;

// 按服务类型检查目标格式，与服务端的目标校验保持一致
// Check the target format by service kind, matching the server target validation
function targetMatchesKind(kind: ServiceKind, target: string): boolean {
	switch (kind) {
		case "http":
			return target.startsWith("http://");
		case "https":
			return target.startsWith("https://");
		case "tcp": {
			const separator = target.lastIndexOf(":");
			if (separator <= 0) return false;
			const host = target.slice(0, separator);
			const portText = target.slice(separator + 1);
			const port = Number(portText);
			return (
				host.length > 0 &&
				/^\d+$/.test(portText) &&
				Number.isInteger(port) &&
				port > 0 &&
				port <= 65535
			);
		}
		case "icmp":
			return !target.includes("://");
	}
}

interface FieldErrors {
	name?: string;
	target?: string;
	kind?: string;
	interval?: string;
	timeout?: string;
}

export function ServiceDialog({
	service,
	onSaved,
}: {
	service?: AdminService;
	onSaved: () => void;
}) {
	const { t } = useAdminTranslation();
	const [open, setOpen] = useState(false);
	const [name, setName] = useState("");
	const [kind, setKind] = useState<ServiceKind>("http");
	const [target, setTarget] = useState("");
	const [interval, setIntervalValue] = useState("60");
	const [timeout, setTimeoutValue] = useState("3000");
	const [enabled, setEnabled] = useState(true);
	const [groups, setGroups] = useState<string[]>([]);
	const [agents, setAgents] = useState<string[]>([]);
	const [groupOptions, setGroupOptions] = useState<MultiSelectOption[]>([]);
	const [agentOptions, setAgentOptions] = useState<MultiSelectOption[]>([]);
	const [optionsLoading, setOptionsLoading] = useState(false);
	const [optionsError, setOptionsError] = useState<string | null>(null);
	const [errors, setErrors] = useState<FieldErrors>({});
	const [generalError, setGeneralError] = useState<string | null>(null);
	const [submitting, setSubmitting] = useState(false);

	const resetFromService = () => {
		setName(service?.name ?? "");
		setKind(service?.kind ?? "http");
		setTarget(service?.target ?? "");
		setIntervalValue(String(service?.interval_seconds ?? 60));
		setTimeoutValue(String(service?.timeout_ms ?? 3000));
		setEnabled(service?.enabled ?? true);
		setGroups(service?.groups ?? []);
		setAgents(service?.agents ?? []);
		setOptionsError(null);
		setErrors({});
		setGeneralError(null);
	};

	useEffect(() => {
		if (!open) return;
		const controller = new AbortController();
		let active = true;
		setOptionsLoading(true);
		setOptionsError(null);
		void Promise.all([
			fetchAdminGroups(controller.signal),
			fetchAdminAgents(controller.signal),
		])
			.then(([groupList, agentList]) => {
				if (!active) return;
				setGroupOptions(
					groupList.map((group) => ({
						value: group.name,
						label: group.name,
					})),
				);
				setAgentOptions(
					agentList.map((agent) => ({
						value: agent.agent_id,
						label: `${agent.display_name || agent.hostname || agent.agent_id} (${agent.agent_id})`,
					})),
				);
			})
			.catch((caught: unknown) => {
				if (!active) return;
				if (caught instanceof DOMException && caught.name === "AbortError")
					return;
				setOptionsError(adminErrorMessage(caught));
			})
			.finally(() => {
				if (active) setOptionsLoading(false);
			});
		return () => {
			active = false;
			controller.abort();
		};
	}, [open]);

	const handleSubmit = async (event: React.FormEvent<HTMLFormElement>) => {
		event.preventDefault();
		if (submitting) return;
		const nextErrors: FieldErrors = {};
		const trimmedName = name.trim();
		const trimmedTarget = target.trim();
		const intervalValue = Number(interval);
		const timeoutValue = Number(timeout);
		if (!trimmedName) nextErrors.name = t("Admin.NameRequired");
		else if (
			utf8ByteLength(trimmedName) > MAX_NAME_LENGTH ||
			hasControlCharacter(trimmedName)
		) {
			nextErrors.name = t("Validation.InvalidForm");
		}
		if (!trimmedTarget) nextErrors.target = t("Admin.TargetRequired");
		else if (
			utf8ByteLength(trimmedTarget) > MAX_TARGET_LENGTH ||
			hasControlCharacter(trimmedTarget)
		) {
			nextErrors.target = t("Validation.InvalidForm");
		} else if (isServiceKind(kind) && !targetMatchesKind(kind, trimmedTarget)) {
			nextErrors.target = t("Admin.InvalidTarget");
		}
		if (!isServiceKind(kind)) nextErrors.kind = t("Admin.InvalidKind");
		if (
			!Number.isInteger(intervalValue) ||
			intervalValue < 5 ||
			intervalValue > 86400
		) {
			nextErrors.interval = t("Admin.InvalidInterval");
		}
		if (
			!Number.isInteger(timeoutValue) ||
			timeoutValue < 500 ||
			timeoutValue > 30000
		) {
			nextErrors.timeout = t("Admin.InvalidTimeout");
		}
		setErrors(nextErrors);
		if (Object.keys(nextErrors).length > 0) return;
		setSubmitting(true);
		setGeneralError(null);
		try {
			await saveAdminService({
				...(service?.id ? { id: service.id } : {}),
				name: trimmedName,
				kind,
				target: trimmedTarget,
				interval_seconds: intervalValue,
				timeout_ms: timeoutValue,
				enabled,
				groups,
				agents,
			});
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
				if (next) resetFromService();
				setOpen(next);
			}}
		>
			<DialogTrigger asChild>
				{service ? (
					<IconButton
						variant="outline"
						icon="edit"
						data-testid={`admin-service-edit-${service.id}`}
					/>
				) : (
					<IconButton icon="plus" data-testid="admin-service-create" />
				)}
			</DialogTrigger>
			<DialogContent className="sm:max-w-xl">
				<ScrollArea className="max-h-[calc(100dvh-5rem)] p-3">
					<div className="items-center mx-1">
						<DialogHeader>
							<DialogTitle>
								{service ? t("EditService") : t("CreateService")}
							</DialogTitle>
							<DialogDescription />
						</DialogHeader>
						<form
							onSubmit={handleSubmit}
							noValidate
							className="space-y-2 my-2"
							data-testid="admin-service-dialog"
						>
							<Field
								label={t("Name")}
								error={errors.name}
								htmlFor={`service-name-${service?.id ?? "new"}`}
							>
								<Input
									id={`service-name-${service?.id ?? "new"}`}
									placeholder={t("Admin.PlaceholderServiceName")}
									value={name}
									onChange={(event) => setName(event.target.value)}
								/>
							</Field>
							<Field
								label={t("Target")}
								description={t(serviceTargetTextKeys(kind).hint)}
								error={errors.target}
								htmlFor={`service-target-${service?.id ?? "new"}`}
							>
								<Input
									id={`service-target-${service?.id ?? "new"}`}
									placeholder={t(serviceTargetTextKeys(kind).placeholder)}
									value={target}
									onChange={(event) => setTarget(event.target.value)}
								/>
							</Field>
							<Field label={t("Type")} error={errors.kind}>
								<Select
									value={kind}
									onValueChange={(value) => {
										if (isServiceKind(value)) setKind(value);
									}}
								>
									<SelectTrigger data-testid="admin-service-kind">
										<SelectValue
											placeholder={t("Admin.PlaceholderServiceType")}
										/>
									</SelectTrigger>
									<SelectContent>
										{KIND_OPTIONS.map((option) => (
											<SelectItem key={option.value} value={option.value}>
												{option.label}
											</SelectItem>
										))}
									</SelectContent>
								</Select>
							</Field>
							<Field
								label={t("Admin.CoverageGroups")}
								description={t("Admin.CoverageHint")}
							>
								<MultiSelect
									options={groupOptions}
									selected={groups}
									onValueChange={setGroups}
									placeholder={
										optionsLoading
											? `${t("Loading")}...`
											: t("Admin.SelectGroups")
									}
									testId="admin-service-groups"
									disabled={optionsLoading}
								/>
							</Field>
							<Field label={t("Admin.CoverageAgents")}>
								<MultiSelect
									options={agentOptions}
									selected={agents}
									onValueChange={setAgents}
									placeholder={
										optionsLoading
											? `${t("Loading")}...`
											: t("Admin.SelectAgents")
									}
									testId="admin-service-agents"
									disabled={optionsLoading}
								/>
							</Field>
							{optionsError ? (
								<p
									role="alert"
									className="text-[0.8rem] font-medium text-destructive"
								>
									{optionsError}
								</p>
							) : null}
							<Field
								label={`${t("Interval")} (s)`}
								error={errors.interval}
								htmlFor={`service-interval-${service?.id ?? "new"}`}
							>
								<Input
									id={`service-interval-${service?.id ?? "new"}`}
									type="number"
									placeholder={t("Admin.PlaceholderInterval")}
									value={interval}
									onChange={(event) => setIntervalValue(event.target.value)}
								/>
							</Field>
							<Field
								label={t("Admin.TimeoutMs")}
								error={errors.timeout}
								htmlFor={`service-timeout-${service?.id ?? "new"}`}
							>
								<Input
									id={`service-timeout-${service?.id ?? "new"}`}
									type="number"
									placeholder={t("Admin.PlaceholderTimeout")}
									value={timeout}
									onChange={(event) => setTimeoutValue(event.target.value)}
								/>
							</Field>
							<div className="flex items-center space-x-2">
								<div className="flex items-center gap-2">
									<Checkbox
										id={`service-enabled-${service?.id ?? "new"}`}
										checked={enabled}
										onCheckedChange={(checked) => setEnabled(checked === true)}
									/>
									<Label
										htmlFor={`service-enabled-${service?.id ?? "new"}`}
										className="text-sm"
									>
										{t("Admin.Enabled")}
									</Label>
								</div>
							</div>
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
									<Button type="button" className="my-2" variant="secondary">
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
