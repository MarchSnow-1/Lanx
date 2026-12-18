// 复制按钮：图标按钮外观，复制成功后短暂显示对勾
// Copy button: icon button look and briefly show a check after copying

import { forwardRef, useState } from "react";
import { toast } from "sonner";
import type { ButtonProps } from "@/admin/components/ui/button";
import { useAdminTranslation } from "@/admin/lib/use-admin-translation";
import { copyToClipboard } from "@/admin/lib/utils";
import { IconButton } from "./xui/icon-button";

interface CopyButtonProps extends ButtonProps {
	text?: string;
}

export const CopyButton = forwardRef<HTMLButtonElement, CopyButtonProps>(
	(props, ref) => {
		const { t } = useAdminTranslation();
		const { text, ...rest } = props;
		const [copied, setCopied] = useState(false);

		const handleCopy = async () => {
			if (!text) {
				toast(t("Admin.Warning"), { description: t("EmptyText") });
				return;
			}
			if (copied) return;
			const ok = await copyToClipboard(text);
			if (!ok) {
				toast(t("Error"), { description: t("Admin.CopyFailed") });
				return;
			}
			setCopied(true);
			setTimeout(() => setCopied(false), 2000);
		};

		return (
			<IconButton
				{...rest}
				ref={ref}
				variant="outline"
				size="icon"
				icon={copied ? "check" : "clipboard"}
				aria-label={t("Admin.Copy")}
				title={t("Admin.Copy")}
				onClick={() => void handleCopy()}
			/>
		);
	},
);
CopyButton.displayName = "CopyButton";
