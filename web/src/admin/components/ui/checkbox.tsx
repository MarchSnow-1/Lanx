// 管理后台复选框基础组件：移植自 nezhahq/admin-frontend 的 shadcn/ui 实现，导入路径与主题变量适配 Lanx 管理端
// Admin shadcn/ui implementation: ported from nezhahq/admin-frontend, with imports and theme variables adapted to the Lanx admin console

import * as CheckboxPrimitive from "@radix-ui/react-checkbox";
import { Check } from "lucide-react";
import {
	type ComponentPropsWithoutRef,
	type ComponentRef,
	forwardRef,
} from "react";
import { cn } from "@/admin/lib/utils";

const Checkbox = forwardRef<
	ComponentRef<typeof CheckboxPrimitive.Root>,
	ComponentPropsWithoutRef<typeof CheckboxPrimitive.Root>
>(({ className, ...props }, ref) => (
	<CheckboxPrimitive.Root
		ref={ref}
		className={cn(
			"flex peer h-4 w-4 shrink-0 rounded-sm border border-primary dark:border-neutral-500 ring-offset-background focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-2 disabled:cursor-not-allowed disabled:opacity-50 data-[state=checked]:bg-primary data-[state=checked]:text-primary-foreground dark:data-[state=checked]:bg-neutral-50 dark:data-[state=checked]:text-neutral-950",
			className,
		)}
		{...props}
	>
		<CheckboxPrimitive.Indicator
			className={cn("flex items-center justify-center text-current")}
		>
			<Check className="h-4 w-4" />
		</CheckboxPrimitive.Indicator>
	</CheckboxPrimitive.Root>
));
Checkbox.displayName = CheckboxPrimitive.Root.displayName;

export { Checkbox };
