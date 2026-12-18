// 移植并适配自 NezhaDash 的详情加载骨架，用于主机详情等待状态
//
// Server detail loading skeleton ported and adapted from NezhaDash for host detail waits

import { useNavigate } from "react-router-dom";
import { BackIcon } from "@/components/Icon";
import { Skeleton } from "@/components/ui/skeleton";

export function ServerDetailChartLoading() {
	return (
		<div>
			<section className="grid grid-cols-1 gap-3 md:grid-cols-2 lg:grid-cols-3">
				<Skeleton className="h-[182px] w-full animate-none rounded-[5px] bg-muted-foreground/10" />
				<Skeleton className="h-[182px] w-full animate-none rounded-[5px] bg-muted-foreground/10" />
				<Skeleton className="h-[182px] w-full animate-none rounded-[5px] bg-muted-foreground/10" />
				<Skeleton className="h-[182px] w-full animate-none rounded-[5px] bg-muted-foreground/10" />
				<Skeleton className="h-[182px] w-full animate-none rounded-[5px] bg-muted-foreground/10" />
				<Skeleton className="h-[182px] w-full animate-none rounded-[5px] bg-muted-foreground/10" />
			</section>
		</div>
	);
}

export function ServerDetailLoading() {
	const navigate = useNavigate();

	return (
		<>
			<button
				type="button"
				onClick={() => {
					navigate("/");
				}}
				className="flex flex-none cursor-pointer items-center gap-0.5 break-all font-semibold text-xl leading-none tracking-tight"
			>
				<BackIcon />
				<Skeleton className="h-[20px] w-24 animate-none rounded-[5px] bg-muted-foreground/10" />
			</button>
			<Skeleton className="mt-3 flex h-[81px] w-1/2 animate-none flex-wrap gap-2 rounded-[5px] bg-muted-foreground/10" />
		</>
	);
}
