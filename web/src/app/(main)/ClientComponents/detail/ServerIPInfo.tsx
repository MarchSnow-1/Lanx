// 主机 IP 信息组件，在 Lanx 未提供归属数据时显示居中提示
//
// Host IP info component showing a centered notice when Lanx provides no ownership data

import { useTranslation } from "react-i18next";

// IP 信息来源未由 Lanx 后端提供：保留 Network 标签中的位置与居中提示，不发起第三方查询也不放宽 CSP
// IP information is not provided by the Lanx backend: keep its place in the Network tab with a centered notice and neither query third parties nor relax CSP
export default function ServerIPInfo({ server_id }: { server_id: string }) {
	const { t } = useTranslation();
	void server_id;
	return (
		<section
			className="mb-4 flex min-h-[42px] flex-col items-center justify-center"
			data-testid="server-ip-info-unavailable"
		>
			<p className="text-muted-foreground text-center text-xs font-medium">
				{t("IPInfo.unavailable")}
			</p>
		</section>
	);
}
