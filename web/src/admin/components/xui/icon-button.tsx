// 管理后台图标按钮组件：移植自 nezhahq/admin-frontend 的图标按钮封装，保留相同图标映射与按钮样式
// Admin icon button component: ported from the icon button wrapper in nezhahq/admin-frontend, keeping the same icon mapping and button styling

import {
	BanIcon,
	Check,
	CircleArrowUp,
	Clipboard,
	CogIcon,
	Download,
	Edit2,
	Expand,
	FolderClosed,
	Menu,
	Minus,
	MoreHorizontal,
	Play,
	Plus,
	Terminal,
	Trash2,
	Upload,
	UserPen,
} from "lucide-react";
import { forwardRef } from "react";
import { Button, type ButtonProps } from "@/admin/components/ui/button";

export interface IconButtonProps extends ButtonProps {
	icon:
		| "clipboard"
		| "check"
		| "edit"
		| "trash"
		| "plus"
		| "terminal"
		| "update"
		| "folder-closed"
		| "play"
		| "download"
		| "upload"
		| "menu"
		| "ban"
		| "expand"
		| "cog"
		| "minus"
		| "user-pen"
		| "more";
}

export const IconButton = forwardRef<HTMLButtonElement, IconButtonProps>(
	({ icon, className, ...props }, ref) => {
		return (
			<Button
				className={`rounded-lg shadow-none${className ? ` ${className}` : ""}`}
				{...props}
				ref={ref}
				size="icon"
			>
				{(() => {
					switch (icon) {
						case "clipboard": {
							return <Clipboard />;
						}
						case "check": {
							return <Check />;
						}
						case "edit": {
							return <Edit2 />;
						}
						case "trash": {
							return <Trash2 />;
						}
						case "plus": {
							return <Plus />;
						}
						case "terminal": {
							return <Terminal />;
						}
						case "update": {
							return <CircleArrowUp />;
						}
						case "folder-closed": {
							return <FolderClosed />;
						}
						case "play": {
							return <Play />;
						}
						case "download": {
							return <Download />;
						}
						case "upload": {
							return <Upload />;
						}
						case "menu": {
							return <Menu />;
						}
						case "ban": {
							return <BanIcon />;
						}
						case "expand": {
							return <Expand />;
						}
						case "cog": {
							return <CogIcon />;
						}
						case "minus": {
							return <Minus />;
						}
						case "user-pen": {
							return <UserPen />;
						}
						case "more": {
							return <MoreHorizontal />;
						}
					}
				})()}
			</Button>
		);
	},
);
