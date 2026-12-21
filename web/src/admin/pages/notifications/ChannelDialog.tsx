// 通知渠道编辑弹窗：支持 Bark 与 Custom Webhook 配置
// Notification channel editor dialog: supports Bark and Custom Webhook configs

import { Field } from "@/admin/components/field";
import { Button } from "@/admin/components/ui/button";
import {
	Dialog,
	DialogContent,
	DialogFooter,
	DialogHeader,
	DialogTitle,
} from "@/admin/components/ui/dialog";
import { Input } from "@/admin/components/ui/input";
import {
	Select,
	SelectContent,
	SelectItem,
	SelectTrigger,
	SelectValue,
} from "@/admin/components/ui/select";
import { Textarea } from "@/admin/components/ui/textarea";
import { useAdminTranslation } from "@/admin/lib/use-admin-translation";
import type { NotificationChannelKind } from "@/admin/types/admin";

interface ChannelDialogProps {
	open: boolean;
	onOpenChange: (open: boolean) => void;
	editingChannelId?: string;
	channelName: string;
	setChannelName: (value: string) => void;
	channelKind: NotificationChannelKind;
	setChannelKind: (value: NotificationChannelKind) => void;
	barkUrl: string;
	setBarkUrl: (value: string) => void;
	barkDeviceKey: string;
	setBarkDeviceKey: (value: string) => void;
	barkSound: string;
	setBarkSound: (value: string) => void;
	barkGroup: string;
	setBarkGroup: (value: string) => void;
	barkIcon: string;
	setBarkIcon: (value: string) => void;
	barkLevel: string;
	setBarkLevel: (value: string) => void;
	webhookUrl: string;
	setWebhookUrl: (value: string) => void;
	webhookMethod: "POST" | "GET" | "PUT";
	setWebhookMethod: (value: "POST" | "GET" | "PUT") => void;
	webhookHeaders: string;
	setWebhookHeaders: (value: string) => void;
	webhookBody: string;
	setWebhookBody: (value: string) => void;
	onSave: () => Promise<void>;
}

export function ChannelDialog({
	open,
	onOpenChange,
	editingChannelId,
	channelName,
	setChannelName,
	channelKind,
	setChannelKind,
	barkUrl,
	setBarkUrl,
	barkDeviceKey,
	setBarkDeviceKey,
	barkSound,
	setBarkSound,
	barkGroup,
	setBarkGroup,
	barkIcon,
	setBarkIcon,
	barkLevel,
	setBarkLevel,
	webhookUrl,
	setWebhookUrl,
	webhookMethod,
	setWebhookMethod,
	webhookHeaders,
	setWebhookHeaders,
	webhookBody,
	setWebhookBody,
	onSave,
}: ChannelDialogProps) {
	const { t } = useAdminTranslation();

	return (
		<Dialog open={open} onOpenChange={onOpenChange}>
			<DialogContent className="max-h-[85vh] overflow-y-auto sm:max-w-lg">
				<DialogHeader>
					<DialogTitle>
						{editingChannelId ? t("Admin.EditChannel") : t("Admin.AddChannel")}
					</DialogTitle>
				</DialogHeader>
				<div className="space-y-3">
					<Field label={t("Name")}>
						<Input
							value={channelName}
							onChange={(e) => setChannelName(e.target.value)}
							data-testid="channel-name-input"
						/>
					</Field>
					<Field label={t("Type")}>
						<Select
							value={channelKind}
							onValueChange={(v) =>
								setChannelKind(v as NotificationChannelKind)
							}
						>
							<SelectTrigger data-testid="channel-kind-select">
								<SelectValue />
							</SelectTrigger>
							<SelectContent>
								<SelectItem value="bark">Bark</SelectItem>
								<SelectItem value="webhook">Custom Webhook</SelectItem>
							</SelectContent>
						</Select>
					</Field>
					{channelKind === "bark" ? (
						<>
							<Field label={t("Admin.BarkUrl")}>
								<Input
									value={barkUrl}
									onChange={(e) => setBarkUrl(e.target.value)}
								/>
							</Field>
							<Field label={t("Admin.BarkDeviceKey")}>
								<Input
									value={barkDeviceKey}
									onChange={(e) => setBarkDeviceKey(e.target.value)}
								/>
							</Field>
							<div className="grid grid-cols-2 gap-2">
								<Field label={t("Admin.BarkSound")}>
									<Input
										value={barkSound}
										onChange={(e) => setBarkSound(e.target.value)}
									/>
								</Field>
								<Field label={t("Admin.BarkGroup")}>
									<Input
										value={barkGroup}
										onChange={(e) => setBarkGroup(e.target.value)}
									/>
								</Field>
								<Field label={t("Admin.BarkIcon")}>
									<Input
										value={barkIcon}
										onChange={(e) => setBarkIcon(e.target.value)}
									/>
								</Field>
								<Field label={t("Admin.BarkLevel")}>
									<Input
										value={barkLevel}
										onChange={(e) => setBarkLevel(e.target.value)}
									/>
								</Field>
							</div>
						</>
					) : (
						<>
							<Field label={t("Admin.WebhookUrl")}>
								<Input
									value={webhookUrl}
									onChange={(e) => setWebhookUrl(e.target.value)}
								/>
							</Field>
							<Field label={t("Admin.WebhookMethod")}>
								<Select
									value={webhookMethod}
									onValueChange={(v) =>
										setWebhookMethod(v as "POST" | "GET" | "PUT")
									}
								>
									<SelectTrigger>
										<SelectValue />
									</SelectTrigger>
									<SelectContent>
										<SelectItem value="POST">POST</SelectItem>
										<SelectItem value="GET">GET</SelectItem>
										<SelectItem value="PUT">PUT</SelectItem>
									</SelectContent>
								</Select>
							</Field>
							<Field label={t("Admin.WebhookHeaders")}>
								<Textarea
									value={webhookHeaders}
									onChange={(e) => setWebhookHeaders(e.target.value)}
								/>
							</Field>
							<Field label={t("Admin.WebhookBody")}>
								<Textarea
									value={webhookBody}
									onChange={(e) => setWebhookBody(e.target.value)}
								/>
							</Field>
						</>
					)}
				</div>
				<DialogFooter>
					<Button onClick={() => void onSave()} data-testid="save-channel-btn">
						{t("Confirm")}
					</Button>
				</DialogFooter>
			</DialogContent>
		</Dialog>
	);
}
