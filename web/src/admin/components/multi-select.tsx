// 管理后台多选组件：保留选值语义，弹窗内把复选列表挂到对话框内容层以避免被滚动区域裁切
// Admin multi-select: keep selection semantics and mount the checkbox list on the dialog content layer in dialogs so scroll areas do not clip it

import { ChevronDown } from "lucide-react";
import {
	useCallback,
	useEffect,
	useId,
	useLayoutEffect,
	useRef,
	useState,
} from "react";
import { createPortal } from "react-dom";
import { useAdminTranslation } from "@/admin/lib/use-admin-translation";
import { cn } from "@/admin/lib/utils";
import { Button } from "./ui/button";
import { Checkbox } from "./ui/checkbox";

export interface MultiSelectOption {
	value: string;
	label: string;
}

interface ListPosition {
	top: number;
	left: number;
	width: number;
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
	const idPrefix = useId();
	const [open, setOpen] = useState(false);
	const [portalContainer, setPortalContainer] = useState<HTMLElement | null>(
		null,
	);
	const [position, setPosition] = useState<ListPosition | null>(null);
	const containerRef = useRef<HTMLDivElement>(null);
	const triggerRef = useRef<HTMLButtonElement>(null);
	const listRef = useRef<HTMLDivElement>(null);
	const selectedLabels = selected.map((value) => {
		return options.find((option) => option.value === value)?.label ?? value;
	});
	const visibleLabels = selectedLabels.slice(0, 2);
	const hiddenCount = selectedLabels.length - visibleLabels.length;
	const summary =
		selectedLabels.length === 0 ? placeholder : visibleLabels.join(", ");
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

	// 挂到对话框内容层后按触发按钮的视口位置重新定位列表
	// After mounting on the dialog content layer, position the list from the trigger viewport rect
	const updatePosition = useCallback(() => {
		const trigger = triggerRef.current;
		const dialog = trigger?.closest<HTMLElement>('[role="dialog"]') ?? null;
		setPortalContainer(dialog);
		if (!trigger || !dialog) {
			setPosition(null);
			return;
		}
		const triggerRect = trigger.getBoundingClientRect();
		const dialogRect = dialog.getBoundingClientRect();
		setPosition({
			top: triggerRect.bottom - dialogRect.top + 4,
			left: triggerRect.left - dialogRect.left,
			width: triggerRect.width,
		});
	}, []);

	useLayoutEffect(() => {
		if (!open) return;
		updatePosition();
		window.addEventListener("resize", updatePosition);
		window.addEventListener("scroll", updatePosition, true);
		return () => {
			window.removeEventListener("resize", updatePosition);
			window.removeEventListener("scroll", updatePosition, true);
		};
	}, [open, updatePosition]);

	useEffect(() => {
		if (!open) return;
		const handlePointerDown = (event: MouseEvent) => {
			const target = event.target as Node;
			if (
				containerRef.current?.contains(target) ||
				listRef.current?.contains(target)
			) {
				return;
			}
			setOpen(false);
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

	const list = (
		<div
			ref={listRef}
			data-testid={testId ? `${testId}-list` : undefined}
			className={cn(
				"z-50 max-h-60 space-y-1 overflow-y-auto rounded-md border bg-popover p-2 text-popover-foreground shadow-md",
				portalContainer ? null : "absolute top-full left-0 mt-1 w-full",
			)}
			style={
				portalContainer && position
					? {
							position: "absolute",
							top: position.top,
							left: position.left,
							width: position.width,
						}
					: undefined
			}
		>
			{options.length === 0 ? (
				<p className="px-1 py-1 text-sm text-muted-foreground">
					{t("NoResults")}
				</p>
			) : (
				<>
					<div className="flex items-center gap-2 rounded-sm px-1.5 py-1.5 text-sm hover:bg-accent">
						<Checkbox
							id={`${idPrefix}-all`}
							checked={allSelected}
							data-testid={testId ? `${testId}-all` : undefined}
							onCheckedChange={(checked) =>
								onValueChange(
									checked === true ? options.map((option) => option.value) : [],
								)
							}
						/>
						<label
							htmlFor={`${idPrefix}-all`}
							className="min-w-0 flex-1 cursor-pointer select-none"
						>
							{t("Admin.SelectAll")}
						</label>
					</div>
					{options.map((option) => {
						const optionId = `${idPrefix}-${option.value}`;
						return (
							<div
								key={option.value}
								className="flex items-center gap-2 rounded-sm px-1.5 py-1.5 text-sm hover:bg-accent"
							>
								<Checkbox
									id={optionId}
									checked={selected.includes(option.value)}
									data-testid={
										testId ? `${testId}-option-${option.value}` : undefined
									}
									onCheckedChange={(checked) =>
										toggle(option.value, checked === true)
									}
								/>
								<label
									htmlFor={optionId}
									className="min-w-0 flex-1 cursor-pointer select-none break-words"
								>
									{option.label}
								</label>
							</div>
						);
					})}
					<div className="mt-1 border-t pt-1">
						<Button
							type="button"
							variant="ghost"
							size="sm"
							className="h-8 w-full justify-center text-muted-foreground"
							disabled={selected.length === 0}
							data-testid={testId ? `${testId}-clear` : undefined}
							onClick={() => onValueChange([])}
						>
							{t("Admin.ClearSelection")}
						</Button>
					</div>
				</>
			)}
		</div>
	);

	return (
		<div ref={containerRef} className="relative w-full min-w-0">
			<Button
				ref={triggerRef}
				type="button"
				variant="outline"
				disabled={disabled}
				data-testid={testId}
				aria-expanded={open}
				title={
					selectedLabels.length > 0 ? selectedLabels.join(", ") : undefined
				}
				onClick={() => setOpen((value) => !value)}
				className="h-10 w-full min-w-0 max-w-full justify-between gap-2 overflow-hidden rounded-md border-input bg-background px-3 py-2 text-left font-normal"
			>
				<span
					className={cn(
						"min-w-0 flex-1 truncate text-left",
						selected.length === 0 && "text-muted-foreground",
					)}
				>
					{summary}
				</span>
				{hiddenCount > 0 ? (
					<span className="shrink-0 rounded bg-muted px-1.5 py-0.5 text-xs font-medium text-muted-foreground">
						+{hiddenCount}
					</span>
				) : null}
				<ChevronDown
					className={cn(
						"h-4 w-4 shrink-0 opacity-50 transition-transform",
						open && "rotate-180",
					)}
					aria-hidden="true"
				/>
			</Button>
			{open
				? portalContainer && position
					? createPortal(list, portalContainer)
					: list
				: null}
		</div>
	);
}
