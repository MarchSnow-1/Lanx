// DDNS Webhook provider 专用表单字段组
// Webhook-specific form fields for DDNS profile dialog

import { useAdminTranslation } from "@/admin/lib/use-admin-translation";
import { Field } from "../field";
import { Input } from "../ui/input";
import {
	Select,
	SelectContent,
	SelectItem,
	SelectTrigger,
	SelectValue,
} from "../ui/select";
import { Textarea } from "../ui/textarea";
import {
	DDNS_METHOD_OPTIONS,
	DDNS_REQUEST_TYPE_OPTIONS,
	type DdnsFieldErrors,
	webhookRequestBodyExample,
	webhookURLExample,
} from "./helpers";

interface WebhookFieldsProps {
	idSuffix: string;
	isEditing: boolean;
	keepHint: string;
	errors: DdnsFieldErrors;
	webhookUrl: string;
	setWebhookUrl: (value: string) => void;
	webhookMethod: string;
	setWebhookMethod: (value: string) => void;
	webhookRequestType: string;
	setWebhookRequestType: (value: string) => void;
	webhookHeaders: string;
	setWebhookHeaders: (value: string) => void;
	webhookRequestBody: string;
	setWebhookRequestBody: (value: string) => void;
}

export function WebhookFields({
	idSuffix,
	isEditing,
	keepHint,
	errors,
	webhookUrl,
	setWebhookUrl,
	webhookMethod,
	setWebhookMethod,
	webhookRequestType,
	setWebhookRequestType,
	webhookHeaders,
	setWebhookHeaders,
	webhookRequestBody,
	setWebhookRequestBody,
}: WebhookFieldsProps) {
	const { t } = useAdminTranslation();

	return (
		<>
			<Field
				label="Webhook URL"
				description={t("DDNSForm.WebhookURLHint")}
				error={errors.webhookUrl}
				htmlFor={`ddns-webhook-url-${idSuffix}`}
			>
				<Input
					id={`ddns-webhook-url-${idSuffix}`}
					placeholder={isEditing ? keepHint : webhookURLExample}
					value={webhookUrl}
					onChange={(event) => setWebhookUrl(event.target.value)}
				/>
			</Field>
			<Field label={`Webhook ${t("RequestMethod")}`}>
				<Select value={webhookMethod} onValueChange={setWebhookMethod}>
					<SelectTrigger data-testid="admin-ddns-webhook-method">
						<SelectValue placeholder={t("DDNSForm.SelectRequestMethod")} />
					</SelectTrigger>
					<SelectContent>
						{DDNS_METHOD_OPTIONS.map((option) => (
							<SelectItem key={option.value} value={option.value}>
								{option.label}
							</SelectItem>
						))}
					</SelectContent>
				</Select>
			</Field>
			<Field label={`Webhook ${t("RequestType")}`}>
				<Select
					value={webhookRequestType}
					onValueChange={setWebhookRequestType}
				>
					<SelectTrigger data-testid="admin-ddns-webhook-request-type">
						<SelectValue placeholder={t("DDNSForm.SelectRequestType")} />
					</SelectTrigger>
					<SelectContent>
						{DDNS_REQUEST_TYPE_OPTIONS.map((option) => (
							<SelectItem key={option.value} value={option.value}>
								{option.label}
							</SelectItem>
						))}
					</SelectContent>
				</Select>
			</Field>
			<Field
				label={`Webhook ${t("RequestHeader")}`}
				description={t("DDNSForm.HeadersHint")}
				error={errors.webhookHeaders}
				htmlFor={`ddns-webhook-headers-${idSuffix}`}
			>
				<Textarea
					id={`ddns-webhook-headers-${idSuffix}`}
					className="resize-y"
					placeholder={isEditing ? keepHint : '{"User-Agent":"Lanx-Server"}'}
					value={webhookHeaders}
					onChange={(event) => setWebhookHeaders(event.target.value)}
				/>
			</Field>
			<Field
				label={`Webhook ${t("RequestBody")}`}
				description={t("DDNSForm.RequestBodyHint")}
				error={errors.webhookRequestBody}
				htmlFor={`ddns-webhook-body-${idSuffix}`}
			>
				<Textarea
					id={`ddns-webhook-body-${idSuffix}`}
					className="resize-y"
					placeholder={isEditing ? keepHint : webhookRequestBodyExample}
					value={webhookRequestBody}
					onChange={(event) => setWebhookRequestBody(event.target.value)}
				/>
			</Field>
		</>
	);
}
