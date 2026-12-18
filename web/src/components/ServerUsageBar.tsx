// 移植并适配自 NezhaDash 的用量条组件，为 Lanx 主机指标提供统一进度显示
//
// Usage bar component ported and adapted from NezhaDash for consistent host metric progress display

import { Progress } from "@/components/ui/progress";
import { useTranslations } from "@/lib/use-translations";

type ServerUsageBarProps = {
	value: number;
};

export default function ServerUsageBar({ value }: ServerUsageBarProps) {
	const t = useTranslations("Common");
	return (
		<Progress
			aria-label={t("serverUsageBar")}
			aria-labelledby={t("serverUsageBar")}
			value={value}
			indicatorClassName={
				value > 90
					? "bg-red-500"
					: value > 70
						? "bg-orange-400"
						: "bg-green-500"
			}
			className={"h-[3px] rounded-sm"}
		/>
	);
}
