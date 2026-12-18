// 管理后台翻译 Hook：显式绑定独立 i18n 实例，避免占用前台全局实例
// Admin translation hook: bind the standalone i18n instance explicitly so the frontend global instance stays untouched

import { useTranslation } from "react-i18next";
import adminI18n from "./i18n";

export function useAdminTranslation() {
	return useTranslation(undefined, { i18n: adminI18n });
}
