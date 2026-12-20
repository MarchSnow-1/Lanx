// 分组管理页：服务器分组列表布局，接入 Lanx 的分组与成员机器接口
// Group management page: server group list layout wired to Lanx group and member APIs

import { useCallback, useEffect, useMemo, useState } from "react";
import { toast } from "sonner";
import { fetchAdminAgents } from "@/admin/api/agents";
import { deleteAdminGroup, fetchAdminGroups } from "@/admin/api/groups";
import { GroupDialog } from "@/admin/components/group-dialog";
import {
	AlertDialog,
	AlertDialogAction,
	AlertDialogCancel,
	AlertDialogContent,
	AlertDialogDescription,
	AlertDialogFooter,
	AlertDialogHeader,
	AlertDialogTitle,
} from "@/admin/components/ui/alert-dialog";
import { buttonVariants } from "@/admin/components/ui/button";
import { Checkbox } from "@/admin/components/ui/checkbox";
import {
	Table,
	TableBody,
	TableCell,
	TableHead,
	TableHeader,
	TableRow,
} from "@/admin/components/ui/table";
import { IconButton } from "@/admin/components/xui/icon-button";
import { useAsyncResource } from "@/admin/hooks/useAsyncResource";
import { adminErrorMessage } from "@/admin/lib/errors";
import { useAdminTranslation } from "@/admin/lib/use-admin-translation";

export default function ServerGroupPage() {
	const { t } = useAdminTranslation();
	const loader = useCallback(
		(signal: AbortSignal) =>
			Promise.all([fetchAdminGroups(signal), fetchAdminAgents(signal)]),
		[],
	);
	const { data, loading, error, refresh } = useAsyncResource(loader);
	const groups = useMemo(() => data?.[0] ?? [], [data]);
	const agents = useMemo(() => data?.[1] ?? [], [data]);
	const [selected, setSelected] = useState<Set<string>>(new Set());
	const [deleteTargets, setDeleteTargets] = useState<string[] | null>(null);
	const [deleting, setDeleting] = useState(false);

	useEffect(() => {
		if (!error) return;
		toast(t("Error"), {
			description: adminErrorMessage(error),
		});
	}, [error, t]);

	useEffect(() => {
		setSelected((current) => {
			const available = new Set(groups.map((group) => group.name));
			let changed = false;
			const next = new Set<string>();
			for (const name of current) {
				if (available.has(name)) next.add(name);
				else changed = true;
			}
			return changed ? next : current;
		});
	}, [groups]);

	const allSelected = groups.length > 0 && selected.size === groups.length;
	const someSelected = selected.size > 0 && !allSelected;

	const toggleAll = (checked: boolean | "indeterminate") => {
		if (checked === true) {
			setSelected(new Set(groups.map((group) => group.name)));
		} else {
			setSelected(new Set());
		}
	};

	const toggleOne = (groupName: string, checked: boolean | "indeterminate") => {
		setSelected((current) => {
			const next = new Set(current);
			if (checked === true) next.add(groupName);
			else next.delete(groupName);
			return next;
		});
	};

	const requestBulkDelete = () => {
		if (selected.size < 1) {
			toast(t("Error"), { description: t("Results.NoRowsAreSelected") });
			return;
		}
		setDeleteTargets([...selected]);
	};

	const handleDelete = async () => {
		if (!deleteTargets || deleting) return;
		setDeleting(true);
		let failed = false;
		for (const name of deleteTargets) {
			try {
				await deleteAdminGroup(name);
				setSelected((current) => {
					const next = new Set(current);
					next.delete(name);
					return next;
				});
			} catch (caught) {
				failed = true;
				toast(t("Error"), {
					description: adminErrorMessage(caught),
				});
			}
		}
		setDeleting(false);
		setDeleteTargets(null);
		if (!failed) toast(t("Success"));
		refresh();
	};

	return (
		<div className="px-3">
			<div className="flex flex-col sm:flex-row sm:items-center justify-between w-full gap-3 mt-6 mb-4">
				<h1 className="text-3xl font-bold tracking-tight">
					{t("ServerGroup")}
				</h1>
				<div className="flex gap-2 flex-wrap shrink-0">
					<IconButton
						variant="destructive"
						icon="trash"
						className="text-white"
						aria-label={t("Delete")}
						data-testid="admin-group-bulk-delete"
						onClick={requestBulkDelete}
					/>
					<GroupDialog groups={groups} agents={agents} onSaved={refresh} />
				</div>
			</div>
			<Table data-testid="admin-groups-table">
				<TableHeader>
					<TableRow>
						<TableHead className="text-sm">
							<Checkbox
								checked={
									allSelected ? true : someSelected ? "indeterminate" : false
								}
								onCheckedChange={toggleAll}
								aria-label={t("Admin.SelectAll")}
							/>
						</TableHead>
						<TableHead className="text-sm">{t("Name")}</TableHead>
						<TableHead className="text-sm">{t("Server")}</TableHead>
						<TableHead className="text-sm">{t("Actions")}</TableHead>
					</TableRow>
				</TableHeader>
				<TableBody>
					{loading && groups.length === 0 ? (
						<TableRow>
							<TableCell colSpan={4} className="h-24 text-center">
								{t("Loading")}...
							</TableCell>
						</TableRow>
					) : groups.length ? (
						groups.map((group) => (
							<TableRow
								key={group.name}
								data-state={selected.has(group.name) && "selected"}
								data-testid={`admin-group-row-${group.name}`}
							>
								<TableCell className="text-xsm">
									<Checkbox
										checked={selected.has(group.name)}
										onCheckedChange={(checked) =>
											toggleOne(group.name, checked)
										}
										aria-label={t("Admin.SelectRow")}
									/>
								</TableCell>
								<TableCell className="text-xsm">
									<div className="max-w-48 whitespace-normal break-words">
										{group.name}
									</div>
								</TableCell>
								<TableCell className="text-xsm">
									<div className="max-w-48 whitespace-normal break-words">
										{group.agents.length ? group.agents.join(", ") : "-"}
									</div>
								</TableCell>
								<TableCell className="text-xsm">
									<div className="flex gap-2">
										<GroupDialog
											group={group}
											groups={groups}
											agents={agents}
											onSaved={refresh}
										/>
										<IconButton
											variant="destructive"
											icon="trash"
											className="text-white"
											aria-label={t("Delete")}
											data-testid={`admin-group-delete-${group.name}`}
											onClick={() => setDeleteTargets([group.name])}
										/>
									</div>
								</TableCell>
							</TableRow>
						))
					) : (
						<TableRow>
							<TableCell colSpan={4} className="h-24 text-center">
								{t("NoResults")}
							</TableCell>
						</TableRow>
					)}
				</TableBody>
			</Table>
			<AlertDialog
				open={deleteTargets !== null}
				onOpenChange={(next) => {
					if (!next) setDeleteTargets(null);
				}}
			>
				<AlertDialogContent className="sm:max-w-lg">
					<AlertDialogHeader>
						<AlertDialogTitle>{t("ConfirmDeletion")}</AlertDialogTitle>
						<AlertDialogDescription>
							{t("Results.ThisOperationIsUnrecoverable")}
						</AlertDialogDescription>
					</AlertDialogHeader>
					<AlertDialogFooter>
						<AlertDialogCancel>{t("Close")}</AlertDialogCancel>
						<AlertDialogAction
							data-testid="admin-group-delete-confirm"
							className={buttonVariants({
								variant: "destructive",
								className: "text-white",
							})}
							onClick={(event) => {
								event.preventDefault();
								void handleDelete();
							}}
						>
							{t("Confirm")}
						</AlertDialogAction>
					</AlertDialogFooter>
				</AlertDialogContent>
			</AlertDialog>
		</div>
	);
}
