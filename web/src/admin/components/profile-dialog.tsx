// 个人信息编辑弹窗：个人资料表单布局，接入 Lanx 的用户名与密码修改接口
// Profile edit dialog: profile form layout wired to the Lanx username/password update API

import { useState } from "react";
import { toast } from "sonner";
import { updateAdminProfile } from "@/admin/api/profile";
import { adminErrorMessage } from "@/admin/lib/errors";
import { useAdminTranslation } from "@/admin/lib/use-admin-translation";
import {
	hasControlCharacter,
	isVisibleAscii,
	utf8ByteLength,
} from "@/admin/lib/validation";
import type { AdminProfileUpdate } from "@/admin/types/admin";
import { CenteredTip } from "./centered-tip";
import { Field } from "./field";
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
import { Label } from "./ui/label";
import { ScrollArea } from "./ui/scroll-area";

const MAX_USERNAME_LENGTH = 64;
const MIN_PASSWORD_LENGTH = 8;
const MAX_PASSWORD_LENGTH = 128;

interface ProfileErrors {
	original_password?: string;
	new_username?: string;
	new_password?: string;
	general?: string;
}

export function ProfileDialog({
	username,
	onUpdated,
	className,
}: {
	username: string;
	onUpdated: () => Promise<void>;
	className?: string;
}) {
	const { t } = useAdminTranslation();
	const [open, setOpen] = useState(false);
	const [originalPassword, setOriginalPassword] = useState("");
	const [newUsername, setNewUsername] = useState("");
	const [newPassword, setNewPassword] = useState("");
	const [errors, setErrors] = useState<ProfileErrors>({});
	const [submitting, setSubmitting] = useState(false);

	const reset = () => {
		setOriginalPassword("");
		setNewUsername("");
		setNewPassword("");
		setErrors({});
	};

	const handleOpenChange = (next: boolean) => {
		if (next) reset();
		setOpen(next);
	};

	const handleSubmit = async (event: React.FormEvent<HTMLFormElement>) => {
		event.preventDefault();
		if (submitting) return;
		const nextErrors: ProfileErrors = {};
		const trimmedUsername = newUsername.trim();
		if (!originalPassword) {
			nextErrors.original_password = t("Admin.PasswordRequired");
		} else if (utf8ByteLength(originalPassword) > MAX_PASSWORD_LENGTH) {
			nextErrors.original_password = t("Admin.PasswordTooLong");
		}
		if (trimmedUsername) {
			if (
				utf8ByteLength(trimmedUsername) > MAX_USERNAME_LENGTH ||
				!isVisibleAscii(trimmedUsername) ||
				hasControlCharacter(trimmedUsername)
			) {
				nextErrors.new_username = t("Admin.UsernameInvalid");
			}
		}
		if (newPassword) {
			if (
				utf8ByteLength(newPassword) < MIN_PASSWORD_LENGTH ||
				utf8ByteLength(newPassword) > MAX_PASSWORD_LENGTH
			) {
				nextErrors.new_password = t("Admin.PasswordInvalid");
			}
		}
		if (!trimmedUsername && !newPassword) {
			nextErrors.general = t("Admin.ProfileNothingToUpdate");
		}
		setErrors(nextErrors);
		if (Object.keys(nextErrors).length > 0) return;
		const payload: AdminProfileUpdate = { original_password: originalPassword };
		if (trimmedUsername) payload.new_username = trimmedUsername;
		if (newPassword) payload.new_password = newPassword;
		setSubmitting(true);
		try {
			await updateAdminProfile(payload);
		} catch (caught) {
			setErrors({ general: adminErrorMessage(caught) });
			setSubmitting(false);
			return;
		}
		try {
			await onUpdated();
		} catch {
			// 用户名修改已成功，刷新失败时由下次会话探测补齐
			// The username update succeeded; a refresh failure is filled in by the next session probe
		}
		setSubmitting(false);
		setOpen(false);
		toast(t("Success"));
	};

	// 禁止密码登录是 Nezha 管理端的账号安全选项，Lanx 暂不支持，保留字段位置并显示居中提示
	// Reject-password login is a Nezha admin account security option not supported by Lanx yet; keep the field slot with a centered tip
	return (
		<Dialog open={open} onOpenChange={handleOpenChange}>
			<DialogTrigger asChild>
				<Button variant="outline" className={className}>
					{t("UpdateProfile")}
				</Button>
			</DialogTrigger>
			<DialogContent className="sm:max-w-xl">
				<ScrollArea className="max-h-[calc(100dvh-5rem)] p-3">
					<div className="items-center mx-1">
						<DialogHeader>
							<DialogTitle>{t("UpdateProfile")}</DialogTitle>
							<DialogDescription />
						</DialogHeader>
						<form
							onSubmit={handleSubmit}
							noValidate
							className="space-y-2 my-2"
							data-testid="admin-profile-dialog"
						>
							<Field
								label={t("NewUsername")}
								description={t("Admin.UsernameHint")}
								error={errors.new_username}
								htmlFor="profile-new-username"
							>
								<Input
									id="profile-new-username"
									data-testid="admin-profile-new-username"
									autoComplete="username"
									placeholder={username}
									value={newUsername}
									onChange={(event) => {
										setNewUsername(event.target.value);
										setErrors((current) => ({
											...current,
											new_username: undefined,
											general: undefined,
										}));
									}}
								/>
							</Field>
							<Field
								label={t("OriginalPassword")}
								error={errors.original_password}
								htmlFor="profile-original-password"
							>
								<Input
									id="profile-original-password"
									data-testid="admin-profile-original-password"
									type="password"
									autoComplete="current-password"
									value={originalPassword}
									onChange={(event) => {
										setOriginalPassword(event.target.value);
										setErrors((current) => ({
											...current,
											original_password: undefined,
											general: undefined,
										}));
									}}
								/>
							</Field>
							<Field
								label={t("NewPassword")}
								description={t("Admin.PasswordHint")}
								error={errors.new_password}
								htmlFor="profile-new-password"
							>
								<Input
									id="profile-new-password"
									data-testid="admin-profile-new-password"
									type="password"
									autoComplete="new-password"
									value={newPassword}
									onChange={(event) => {
										setNewPassword(event.target.value);
										setErrors((current) => ({
											...current,
											new_password: undefined,
											general: undefined,
										}));
									}}
								/>
							</Field>
							<div
								className="space-y-2"
								data-testid="admin-profile-reject-password"
							>
								<Label>{t("RejectPassword")}</Label>
								<CenteredTip
									testId="admin-profile-reject-password-tip"
									title={t("Admin.RejectPasswordUnsupported")}
								/>
							</div>
							{errors.general ? (
								<p
									role="alert"
									className="text-[0.8rem] font-medium text-destructive"
								>
									{errors.general}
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
