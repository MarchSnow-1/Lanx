// Agent 元数据编辑弹窗：服务器编辑弹窗布局，只保留 Lanx 后端支持的字段
// Agent metadata edit dialog: server edit dialog layout with only the fields the Lanx backend supports

import { useState } from "react";
import { toast } from "sonner";
import { updateAgentMetadata } from "@/admin/api/agents";
import { adminErrorMessage } from "@/admin/lib/errors";
import { useAdminTranslation } from "@/admin/lib/use-admin-translation";
import { hasControlCharacter, utf8ByteLength } from "@/admin/lib/validation";
import type { AdminAgent } from "@/admin/types/admin";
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
import { Textarea } from "./ui/textarea";
import { IconButton } from "./xui/icon-button";

const MAX_TAGS = 16;
const MAX_TAG_LENGTH = 32;
const MAX_NAME_LENGTH = 128;
const MAX_GROUP_LENGTH = 64;
const MAX_NOTE_LENGTH = 256;

export function AgentEditDialog({
	agent,
	onSaved,
}: {
	agent: AdminAgent;
	onSaved: () => void;
}) {
	const { t } = useAdminTranslation();
	const [open, setOpen] = useState(false);
	const [displayName, setDisplayName] = useState("");
	const [groupName, setGroupName] = useState("");
	const [region, setRegion] = useState("");
	const [tagsText, setTagsText] = useState("");
	const [displayIndex, setDisplayIndex] = useState("0");
	const [hideForGuest, setHideForGuest] = useState(false);
	const [note, setNote] = useState("");
	const [publicNote, setPublicNote] = useState("");
	const [reportInterval, setReportInterval] = useState("");
	const [error, setError] = useState<string | null>(null);
	const [regionError, setRegionError] = useState<string | null>(null);
	const [intervalError, setIntervalError] = useState<string | null>(null);
	const [submitting, setSubmitting] = useState(false);

	const resetFromAgent = () => {
		setDisplayName(agent.display_name ?? "");
		setGroupName(agent.group_name ?? "");
		setRegion(agent.region ?? "");
		setTagsText((agent.tags ?? []).join(", "));
		setDisplayIndex(String(agent.display_index ?? 0));
		setHideForGuest(agent.hide_for_guest ?? false);
		setNote(agent.note ?? "");
		setPublicNote(agent.public_note ?? "");
		setReportInterval(
			agent.report_interval_seconds != null
				? String(agent.report_interval_seconds)
				: "",
		);
		setError(null);
		setRegionError(null);
		setIntervalError(null);
	};

	const handleOpenChange = (next: boolean) => {
		if (next) resetFromAgent();
		setOpen(next);
	};

	const handleSubmit = async (event: React.FormEvent<HTMLFormElement>) => {
		event.preventDefault();
		if (submitting) return;
		const parsedIndex = Number(displayIndex);
		if (!Number.isInteger(parsedIndex)) {
			setError(t("Validation.InvalidForm"));
			return;
		}
		const tags = tagsText
			.split(",")
			.map((tag) => tag.trim())
			.filter(Boolean);
		const trimmedName = displayName.trim();
		const trimmedGroup = groupName.trim();
		const trimmedRegion = region.trim().toUpperCase();
		const trimmedNote = note.trim();
		const trimmedPublicNote = publicNote.trim();
		setRegionError(null);
		setIntervalError(null);
		if (trimmedRegion && !/^[A-Z0-9]{2,8}$/.test(trimmedRegion)) {
			setRegionError(t("Admin.InvalidRegion"));
			return;
		}
		const trimmedInterval = reportInterval.trim();
		let parsedInterval: number | null = null;
		if (trimmedInterval.length > 0) {
			const value = Number(trimmedInterval);
			if (!Number.isInteger(value) || value < 1 || value > 3600) {
				setIntervalError(t("Admin.InvalidReportInterval"));
				return;
			}
			parsedInterval = value;
		}
		if (
			tags.length > MAX_TAGS ||
			tags.some(
				(tag) =>
					utf8ByteLength(tag) > MAX_TAG_LENGTH || hasControlCharacter(tag),
			) ||
			utf8ByteLength(trimmedName) > MAX_NAME_LENGTH ||
			utf8ByteLength(trimmedGroup) > MAX_GROUP_LENGTH ||
			utf8ByteLength(trimmedNote) > MAX_NOTE_LENGTH ||
			utf8ByteLength(trimmedPublicNote) > MAX_NOTE_LENGTH ||
			hasControlCharacter(trimmedName) ||
			hasControlCharacter(trimmedGroup) ||
			hasControlCharacter(trimmedNote) ||
			hasControlCharacter(trimmedPublicNote)
		) {
			setError(t("Validation.InvalidForm"));
			return;
		}
		setSubmitting(true);
		setError(null);
		try {
			await updateAgentMetadata(agent.agent_id, {
				// 服务端把 null 视为保留原值，清空分组或备注需发送空字符串
				// The server treats null as keep-existing, so clearing group or note sends an empty string
				display_name: trimmedName || null,
				group_name: trimmedGroup,
				region: trimmedRegion,
				tags,
				display_index: parsedIndex,
				hide_for_guest: hideForGuest,
				note: trimmedNote,
				public_note: trimmedPublicNote,
				// DDNS 绑定统一在 DDNS 页面维护，此处原样保留已有配置避免覆盖
				// DDNS bindings are managed on the DDNS page; preserve existing values here so editing metadata never clears them
				enable_ddns: agent.enable_ddns ?? false,
				ddns_profiles: agent.ddns_profiles ?? [],
				report_interval_seconds: parsedInterval,
			});
		} catch (caught) {
			setError(adminErrorMessage(caught));
			setSubmitting(false);
			return;
		}
		setSubmitting(false);
		setOpen(false);
		toast(t("Success"));
		onSaved();
	};

	return (
		<Dialog open={open} onOpenChange={handleOpenChange}>
			<DialogTrigger asChild>
				<IconButton
					variant="ghost"
					icon="edit"
					data-testid={`admin-agent-edit-${agent.agent_id}`}
				/>
			</DialogTrigger>
			<DialogContent
				className="sm:max-w-xl"
				onInteractOutside={(event) => event.preventDefault()}
				onEscapeKeyDown={(event) => event.preventDefault()}
			>
				<ScrollArea className="max-h-[calc(100dvh-5rem)] p-3">
					<div className="items-center mx-1">
						<DialogHeader>
							<DialogTitle>{t("EditServer")}</DialogTitle>
							<DialogDescription />
						</DialogHeader>
						<form onSubmit={handleSubmit} noValidate className="space-y-2 my-2">
							<Field label={t("Name")} htmlFor={`agent-name-${agent.agent_id}`}>
								<Input
									id={`agent-name-${agent.agent_id}`}
									placeholder={t("Admin.PlaceholderServerName")}
									value={displayName}
									onChange={(event) => setDisplayName(event.target.value)}
								/>
							</Field>
							<Field
								label={t("Weight")}
								htmlFor={`agent-index-${agent.agent_id}`}
							>
								<Input
									id={`agent-index-${agent.agent_id}`}
									type="number"
									placeholder={t("Admin.PlaceholderWeight")}
									value={displayIndex}
									onChange={(event) => setDisplayIndex(event.target.value)}
								/>
							</Field>
							<Field
								label={t("Admin.Group")}
								htmlFor={`agent-group-${agent.agent_id}`}
							>
								<Input
									id={`agent-group-${agent.agent_id}`}
									placeholder={t("Admin.Group")}
									value={groupName}
									onChange={(event) => setGroupName(event.target.value)}
								/>
							</Field>
							<Field
								label={t("Admin.Region")}
								description={t("Admin.RegionHint")}
								error={regionError ?? undefined}
								htmlFor={`agent-region-${agent.agent_id}`}
							>
								<Input
									id={`agent-region-${agent.agent_id}`}
									data-testid={`admin-agent-region-${agent.agent_id}`}
									placeholder={t("Admin.PlaceholderRegion")}
									value={region}
									onChange={(event) => {
										setRegion(event.target.value);
										setRegionError(null);
									}}
								/>
							</Field>
							<Field
								label={t("Admin.Tags")}
								description={t("Admin.TagHint")}
								htmlFor={`agent-tags-${agent.agent_id}`}
							>
								<Input
									id={`agent-tags-${agent.agent_id}`}
									placeholder={t("Admin.PlaceholderTags")}
									value={tagsText}
									onChange={(event) => setTagsText(event.target.value)}
								/>
							</Field>
							<div className="flex items-center space-x-2">
								<div className="flex items-center gap-2">
									<Checkbox
										id={`agent-hide-${agent.agent_id}`}
										checked={hideForGuest}
										onCheckedChange={(checked) =>
											setHideForGuest(checked === true)
										}
									/>
									<Label
										htmlFor={`agent-hide-${agent.agent_id}`}
										className="text-sm"
									>
										{t("HideForGuest")}
									</Label>
								</div>
							</div>
							<Field
								label={t("Admin.PrivateNote")}
								htmlFor={`agent-note-${agent.agent_id}`}
							>
								<Textarea
									id={`agent-note-${agent.agent_id}`}
									className="resize-none"
									value={note}
									onChange={(event) => setNote(event.target.value)}
								/>
							</Field>
							<Field
								label={t("Admin.PublicNoteLabel")}
								htmlFor={`agent-public-note-${agent.agent_id}`}
							>
								<Textarea
									id={`agent-public-note-${agent.agent_id}`}
									className="resize-none"
									value={publicNote}
									onChange={(event) => setPublicNote(event.target.value)}
								/>
							</Field>
							<Field
								label={t("Admin.ReportIntervalSeconds")}
								description={t("Admin.ReportIntervalSecondsHint")}
								error={intervalError ?? undefined}
								htmlFor={`agent-report-interval-${agent.agent_id}`}
							>
								<Input
									id={`agent-report-interval-${agent.agent_id}`}
									data-testid={`admin-agent-report-interval-${agent.agent_id}`}
									type="number"
									min={1}
									max={3600}
									placeholder={t("Admin.PlaceholderReportInterval")}
									value={reportInterval}
									onChange={(event) => {
										setReportInterval(event.target.value);
										setIntervalError(null);
									}}
								/>
							</Field>
							{error ? (
								<p
									role="alert"
									className="text-[0.8rem] font-medium text-destructive"
								>
									{error}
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
