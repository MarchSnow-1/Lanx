// 适配自 shadcn/ui 与 Radix UI 的基础界面组件，为 Lanx 前台提供统一的样式与交互
//
// Base UI component adapted from shadcn/ui and Radix UI, providing unified styling and interaction for the Lanx dashboard

"use client";

import * as ProgressPrimitive from "@radix-ui/react-progress";
import * as React from "react";
import { cn } from "@/lib/utils";

const Progress = React.forwardRef<
	React.ElementRef<typeof ProgressPrimitive.Root>,
	React.ComponentPropsWithoutRef<typeof ProgressPrimitive.Root> & {
		// 可选属性用于自定义指示器类名
		// Optional property to customise the indicator class name
		indicatorClassName?: string;
	}
>(({ className, value, indicatorClassName, ...props }, ref) => (
	<ProgressPrimitive.Root
		ref={ref}
		className={cn(
			"relative h-4 w-full overflow-hidden rounded-full bg-secondary",
			className,
		)}
		{...props}
	>
		<ProgressPrimitive.Indicator
			className={cn(
				"h-full w-full flex-1 transition-all",
				// 使用传入的指示器类名，否则回退到主色背景
				// Use the supplied indicator class name or fall back to the primary background
				indicatorClassName || "bg-primary",
			)}
			style={{ transform: `translateX(-${100 - (value || 0)}%)` }}
		/>
	</ProgressPrimitive.Root>
));
Progress.displayName = ProgressPrimitive.Root.displayName;

export { Progress };
