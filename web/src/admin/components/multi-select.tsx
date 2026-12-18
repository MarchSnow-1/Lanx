// 管理后台多选组件：保留选值语义，以浮层下拉复选列表适配弹窗内的表单
// Admin multi-select: keep selection semantics and use a floating dropdown checkbox list for forms inside dialogs

import { ChevronDown } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { useAdminTranslation } from "@/admin/lib/use-admin-translation";
import { cn } from "@/admin/lib/utils";
import { Button } from "./ui/button";
import { Checkbox } from "./ui/checkbox";

export interface MultiSelectOption {
	value: string;
	label: string;
}

export function MultiSelect({
	options,
	selected,
	onValueChange,
	placeholder,
	testId,
	disabled = false,
}: {
	options: MultiSelectOption[];
	selected: string[];
	onValueChange: (values: string[]) => void;
	placeholder: string;
	testId?: string;
	disabled?: boolean;
}) {
	const { t } = useAdminTranslation();
	const [open, setOpen] = useState(false);
	const containerRef = useRef<HTMLDivElement>(null);
	const selectedLabels = selected.map((value) => {
		return options.find((option) => option.value === value)?.label ?? value;
	});
	const summary =
		selectedLabels.length === 0
			? placeholder
			: selectedLabels.length > 3
				? `${selectedLabels.slice(0, 3).join(", ")} +${selectedLabels.length - 3}`
				: selectedLabels.join(", ");
	const allSelected =
		options.length > 0 &&
		options.every((option) => selected.includes(option.value));

	const toggle = (value: string, checked: boolean) => {
		if (checked) {
			if (selected.includes(value)) return;
			onValueChange([...selected, value]);
			return;
		}
		onValueChange(selected.filter((item) => item !== value));
	};

	useEffect(() => {
		if (!open) return;
		const handlePointerDown = (event: MouseEvent) => {
			if (!containerRef.current?.contains(event.target as Node)) {
				setOpen(false);
			}
		};
		const handleKeyDown = (event: KeyboardEvent) => {
			if (event.key === "Escape") setOpen(false);
		};
		document.addEventListener("mousedown", handlePointerDown);
		document.addEventListener("keydown", handleKeyDown);
		return () => {
			document.removeEventListener("mousedown", handlePointerDown);
			document.removeEventListener("keydown", handleKeyDown);
		};
	}, [open]);

	return (
		<div ref={containerRef} className="relative">
			<Button
				type="button"
				variant="outline"
				disabled={disabled}
				data-testid={testId}
				aria-expanded={open}
				onClick={() => setOpen((value) => !value)}
				className="h-10 w-full justify-between rounded-md border-input bg-background px-3 py-2 text-left font-normal"
			>
				<span
					className={cn(
						"line-clamp-1 min-w-0 flex-1 text-left",
						selected.length === 0 && "text-muted-foreground",
					)}
				>
					{summary}
				</span>
				<ChevronDown
					className={cn(
						"h-4 w-4 shrink-0 opacity-50 transition-transform",
						open && "rotate-180",
					)}
					aria-hidden="true"
				/>
			</Button>
			{open ? (
				<div
					data-testid={testId ? `${testId}-list` : undefined}
					className="absolute top-full left-0 z-50 mt-1 max-h-60 w-full space-y-1 overflow-y-auto rounded-md border bg-popover p-2 text-popover-foreground shadow-md"
				>
					{options.length === 0 ? (
						<p className="px-1 py-1 text-sm text-muted-foreground">
							{t("NoResults")}
						</p>
					) : (
						<>
							<div className="flex items-center gap-2 rounded-sm px-1 py-1 text-sm hover:bg-accent">
								<Checkbox
									checked={allSelected}
									data-testid={testId ? `${testId}-all` : undefined}
									onCheckedChange={(checked) =>
										onValueChange(
											checked === true
												? options.map((option) => option.value)
												: [],
										)
									}
								/>
								<span>{t("Admin.SelectAll")}</span>
							</div>
							{options.map((option) => (
								<div
									key={option.value}
									className="flex items-center gap-2 rounded-sm px-1 py-1 text-sm hover:bg-accent"
								>
									<Checkbox
										checked={selected.includes(option.value)}
										data-testid={
											testId ? `${testId}-option-${option.value}` : undefined
										}
										onCheckedChange={(checked) =>
											toggle(option.value, checked === true)
										}
									/>
									<span className="min-w-0 break-words">{option.label}</span>
								</div>
							))}
							<Button
								type="button"
								variant="ghost"
								size="sm"
								disabled={selected.length === 0}
								data-testid={testId ? `${testId}-clear` : undefined}
								onClick={() => onValueChange([])}
							>
								{t("Admin.ClearSelection")}
							</Button>
						</>
					)}
				</div>
			) : null}
		</div>
	);
}
