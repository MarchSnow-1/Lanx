// 轻量表单字段布局：提供 FormItem 的间距与错误提示样式
// Lightweight form field layout: FormItem spacing and error message styling

import type { ReactNode } from "react";
import { Label } from "@/admin/components/ui/label";

export function Field({
	label,
	description,
	error,
	htmlFor,
	children,
}: {
	label: ReactNode;
	description?: ReactNode;
	error?: ReactNode;
	htmlFor?: string;
	children: ReactNode;
}) {
	return (
		<div className="space-y-2">
			<Label htmlFor={htmlFor}>{label}</Label>
			{children}
			{description ? (
				<p className="text-sm text-muted-foreground break-words [overflow-wrap:anywhere]">
					{description}
				</p>
			) : null}
			{error ? (
				<p className="text-[0.8rem] font-medium text-destructive">{error}</p>
			) : null}
		</div>
	);
}
