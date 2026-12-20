// 信息悬浮提示：在标签或标题旁显示小 i 图标，悬停或聚焦时展示说明文案
// Info hover tooltip: displays a small info icon next to a label or heading and shows help text on hover or focus

import { Info } from "lucide-react";
import type { ReactNode } from "react";
import {
	Tooltip,
	TooltipContent,
	TooltipProvider,
	TooltipTrigger,
} from "@/components/ui/tooltip";

export function InfoTooltip({
	content,
	label,
}: {
	content: ReactNode;
	label?: string;
}) {
	return (
		<TooltipProvider delayDuration={150}>
			<Tooltip>
				<TooltipTrigger asChild>
					<button
						type="button"
						aria-label={
							label ?? (typeof content === "string" ? content : undefined)
						}
						className="inline-flex h-4 w-4 shrink-0 items-center justify-center rounded-full text-muted-foreground transition-colors hover:text-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
					>
						<Info className="h-3.5 w-3.5" aria-hidden="true" />
					</button>
				</TooltipTrigger>
				<TooltipContent className="max-w-xs break-words text-xs leading-relaxed">
					{content}
				</TooltipContent>
			</Tooltip>
		</TooltipProvider>
	);
}
