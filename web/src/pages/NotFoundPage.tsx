// 前台 404 页面，提示路径不存在并提供返回入口
//
// Dashboard 404 page for missing paths with a return entry

import { useTranslation } from "react-i18next";
import { Link } from "react-router-dom";

// 404 内容使用提示与返回链接，外层页头页脚由共享布局提供
// 404 content uses a notice and back link; the shared layout provides the header and footer
export default function NotFoundPage() {
	const { t } = useTranslation();

	return (
		<section className="flex flex-1 flex-col items-center justify-center gap-2 py-20">
			<p className="font-semibold text-sm">
				{t("NotFoundPage.h1_490-590_404NotFound")}
			</p>
			<Link to="/" className="flex items-center gap-1">
				<p className="font-medium text-sm opacity-40">
					{t("NotFoundPage.h1_490-590_404NotFoundBack")}
				</p>
			</Link>
		</section>
	);
}
