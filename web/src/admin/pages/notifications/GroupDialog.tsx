// 通知组编辑弹窗：管理分组名称及绑定的通知渠道
// Notification group editor dialog: manages group name and bound notification channels

import { Field } from "@/admin/components/field";
import {
	MultiSelect,
	type MultiSelectOption,
} from "@/admin/components/multi-select";
import { Button } from "@/admin/components/ui/button";
import {
	Dialog,
	DialogContent,
	DialogFooter,
	DialogHeader,
	DialogTitle,
} from "@/admin/components/ui/dialog";
import { Input } from "@/admin/components/ui/input";
import { useAdminTranslation } from "@/admin/lib/use-admin-translation";

interface GroupDialogProps {
	open: boolean;
	onOpenChange: (open: boolean) => void;
	editingGroupId?: string;
	groupName: string;
	setGroupName: (value: string) => void;
	groupChannelIds: string[];
	setGroupChannelIds: (values: string[]) => void;
	channelOptions: MultiSelectOption[];
	onSave: () => Promise<void>;
}

export function GroupDialog({
	open,
	onOpenChange,
	editingGroupId,
	groupName,
	setGroupName,
	groupChannelIds,
	setGroupChannelIds,
	channelOptions,
	onSave,
}: GroupDialogProps) {
	const { t } = useAdminTranslation();

	return (
		<Dialog open={open} onOpenChange={onOpenChange}>
			<DialogContent className="sm:max-w-md">
				<DialogHeader>
					<DialogTitle>
						{editingGroupId
							? t("Admin.EditNotificationGroup")
							: t("Admin.AddNotificationGroup")}
					</DialogTitle>
				</DialogHeader>
				<div className="space-y-3">
					<Field label={t("Name")}>
						<Input
							value={groupName}
							onChange={(e) => setGroupName(e.target.value)}
							data-testid="notif-group-name-input"
						/>
					</Field>
					<Field label={t("Admin.NotificationChannels")}>
						<MultiSelect
							options={channelOptions}
							selected={groupChannelIds}
							onValueChange={setGroupChannelIds}
							placeholder={t("Admin.SelectChannels")}
						/>
					</Field>
				</div>
				<DialogFooter>
					<Button
						onClick={() => void onSave()}
						data-testid="save-notif-group-btn"
					>
						{t("Confirm")}
					</Button>
				</DialogFooter>
			</DialogContent>
		</Dialog>
	);
}
