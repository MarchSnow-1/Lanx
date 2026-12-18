// 管理后台分隔线基础组件：移植自 nezhahq/admin-frontend 的 shadcn/ui 实现，导入路径与主题变量适配 Lanx 管理端
// Admin shadcn/ui implementation: ported from nezhahq/admin-frontend, with imports and theme variables adapted to the Lanx admin console

import * as SeparatorPrimitive from "@radix-ui/react-separator";
import {
	type ComponentPropsWithoutRef,
	type ComponentRef,
	forwardRef,
} from "react";
import { cn } from "@/admin/lib/utils";

const Separator = forwardRef<
	ComponentRef<typeof SeparatorPrimitive.Root>,
	ComponentPropsWithoutRef<typeof SeparatorPrimitive.Root>
>(
	(
		{ className, orientation = "horizontal", decorative = true, ...props },
		ref,
	) => (
		<SeparatorPrimitive.Root
			ref={ref}
			decorative={decorative}
			orientation={orientation}
			className={cn(
				"shrink-0 bg-border",
				orientation === "horizontal" ? "h-[1px] w-full" : "h-full w-[1px]",
				className,
			)}
			{...props}
		/>
	),
);
Separator.displayName = SeparatorPrimitive.Root.displayName;

export { Separator };
