// 分组创建/编辑弹窗：服务器分组表单布局，用名称作为主键并选择成员机器
// Group create/edit dialog: server group form layout, using the name as the key and selecting member machines

import { useState } from "react";
import { toast } from "sonner";
import { deleteAdminGroup, saveAdminGroup } from "@/admin/api/groups";
import { adminErrorMessage } from "@/admin/lib/errors";
import { useAdminTranslation } from "@/admin/lib/use-admin-translation";
import { hasControlCharacter, utf8ByteLength } from "@/admin/lib/validation";
import type { AdminAgent, AdminGroup } from "@/admin/types/admin";
import { Field } from "./field";
import { MultiSelect, type MultiSelectOption } from "./multi-select";
import { Button } from "./ui/button";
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
import { ScrollArea } from "./ui/scroll-area";
import { IconButton } from "./xui/icon-button";

const MAX_GROUP_NAME_LENGTH = 64;

export function GroupDialog({
	group,
	groups,
	agents,
	onSaved,
}: {
	group?: AdminGroup;
	groups: AdminGroup[];
	agents: AdminAgent[];
	onSaved: () => void;
}) {
	const { t } = useAdminTranslation();
	const [open, setOpen] = useState(false);
	const [name, setName] = useState("");
	const [memberIds, setMemberIds] = useState<string[]>([]);
	const [nameError, setNameError] = useState<string | null>(null);
	const [generalError, setGeneralError] = useState<string | null>(null);
	const [submitting, setSubmitting] = useState(false);

	const labelCounts = new Map<string, number>();
	for (const agent of agents) {
		const base = agent.display_name || agent.hostname || agent.agent_id;
		labelCounts.set(base, (labelCounts.get(base) ?? 0) + 1);
	}
	const agentOptions: MultiSelectOption[] = agents.map((agent) => {
		const base = agent.display_name || agent.hostname || agent.agent_id;
		return {
			value: agent.agent_id,
			// 仅在名称重复时附加 agent_id 区分，避免长 ID 撑宽多选框与列表
			// Append agent_id only when display labels collide so long IDs do not bloat the selector
			label:
				(labelCounts.get(base) ?? 0) > 1 ? `${base} (${agent.agent_id})` : base,
		};
	});

	const resetFromGroup = () => {
		setName(group?.name ?? "");
		setMemberIds(group?.agents ?? []);
		setNameError(null);
		setGeneralError(null);
	};

	const handleOpenChange = (next: boolean) => {
		if (next) resetFromGroup();
		setOpen(next);
	};

	const handleSubmit = async (event: React.FormEvent<HTMLFormElement>) => {
		event.preventDefault();
		if (submitting) return;
		const trimmedName = name.trim();
		if (
			!trimmedName ||
			utf8ByteLength(trimmedName) > MAX_GROUP_NAME_LENGTH ||
			hasControlCharacter(trimmedName)
		) {
			setNameError(t("Admin.GroupNameRequired"));
			return;
		}
		if (
			trimmedName !== group?.name &&
			groups.some((item) => item.name === trimmedName)
		) {
			setNameError(t("Admin.GroupNameExists"));
			return;
		}
		setNameError(null);
		setGeneralError(null);
		setSubmitting(true);
		try {
			await saveAdminGroup({ name: trimmedName, agents: memberIds });
			// 分组名是 API 主键；改名时先创建新名称并迁移成员，再删除旧分组
			// The group name is the API key; renaming first creates the new name and moves members, then deletes the old group
			if (group && trimmedName !== group.name) {
				await deleteAdminGroup(group.name);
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
		<Dialog open={open} onOpenChange={handleOpenChange}>
			<DialogTrigger asChild>
				{group ? (
					<IconButton
						variant="outline"
						icon="edit"
						aria-label={t("EditServerGroup")}
						data-testid={`admin-group-edit-${group.name}`}
					/>
				) : (
					<IconButton
						icon="plus"
						aria-label={t("CreateServerGroup")}
						data-testid="admin-group-create"
					/>
				)}
			</DialogTrigger>
			<DialogContent className="sm:max-w-xl">
				<ScrollArea className="min-w-0 max-h-[calc(100dvh-5rem)] p-3">
					<div className="min-w-0 items-center mx-1">
						<DialogHeader>
							<DialogTitle>
								{group ? t("EditServerGroup") : t("CreateServerGroup")}
							</DialogTitle>
							<DialogDescription />
						</DialogHeader>
						<form onSubmit={handleSubmit} noValidate className="space-y-2 my-2">
							<Field
								label={t("Name")}
								error={nameError ?? undefined}
								htmlFor={`group-name-${group?.name ?? "new"}`}
							>
								<Input
									id={`group-name-${group?.name ?? "new"}`}
									data-testid="admin-group-name"
									placeholder={t("Admin.GroupNamePlaceholder")}
									value={name}
									onChange={(event) => {
										setName(event.target.value);
										setNameError(null);
									}}
								/>
							</Field>
							<Field label={t("Server")}>
								<MultiSelect
									options={agentOptions}
									selected={memberIds}
									onValueChange={setMemberIds}
									placeholder={t("Admin.SelectAgents")}
									testId="admin-group-agents"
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
									<Button type="button" className="my-2" variant="secondary">
										{t("Close")}
									</Button>
								</DialogClose>
								<Button type="submit" className="my-2" disabled={submitting}>
									{t("Confirm")}
								</Button>
							</DialogFooter>
						</form>
					</div>
				</ScrollArea>
			</DialogContent>
		</Dialog>
	);
}
