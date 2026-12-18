// 适配自 shadcn/ui 与 Radix UI 的基础界面组件，为 Lanx 前台提供统一的样式与交互
//
// Base UI component adapted from shadcn/ui and Radix UI, providing unified styling and interaction for the Lanx dashboard

import { cn } from "@/lib/utils";

function Skeleton({
	className,
	...props
}: React.HTMLAttributes<HTMLDivElement>) {
	return (
		<div
			className={cn("animate-pulse rounded-md bg-muted", className)}
			{...props}
		/>
	);
}

export { Skeleton };
