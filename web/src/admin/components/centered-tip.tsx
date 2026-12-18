// 居中提示区：后端暂未提供的能力保留布局位置，只显示说明文字
// Centered tip area: features without a backend keep their layout slot and show only explanatory text

import { CircleAlert } from "lucide-react";
import type { ReactNode } from "react";

export function CenteredTip({
	testId,
	title,
	hint,
	className,
}: {
	testId?: string;
	title: ReactNode;
	hint?: ReactNode;
	className?: string;
}) {
	return (
		<div
			data-testid={testId}
			className={`flex min-h-40 w-full flex-col items-center justify-center gap-2 rounded-md border border-dashed p-6 text-center ${className ?? ""}`}
		>
			<CircleAlert
				className="h-5 w-5 text-muted-foreground"
				aria-hidden="true"
			/>
			<p className="text-sm font-medium text-foreground">{title}</p>
			{hint ? (
				<p className="max-w-prose text-xs text-muted-foreground">{hint}</p>
			) : null}
		</div>
	);
}
