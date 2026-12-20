// 轻量表单字段布局：提供 FormItem 的间距与错误提示样式
// Lightweight form field layout: FormItem spacing and error message styling

import type { ReactNode } from "react";
import { InfoTooltip } from "@/admin/components/info-tooltip";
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
			<div className="flex items-center gap-1.5">
				<Label htmlFor={htmlFor}>{label}</Label>
				{description ? <InfoTooltip content={description} /> : null}
			</div>
			{children}
			{error ? (
				<p className="text-[0.8rem] font-medium text-destructive">{error}</p>
			) : null}
		</div>
	);
}
