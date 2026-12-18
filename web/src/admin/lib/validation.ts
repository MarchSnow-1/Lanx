// 管理后台输入校验辅助：按 UTF-8 字节长度与控制字符判断，与服务端管理接口的约束保持一致
// Admin input validation helpers: UTF-8 byte lengths and control character checks matching the server admin API constraints

export function utf8ByteLength(value: string): number {
	return new TextEncoder().encode(value).length;
}

export function hasControlCharacter(value: string): boolean {
	for (let index = 0; index < value.length; index += 1) {
		const code = value.charCodeAt(index);
		if (code <= 0x1f || code === 0x7f) return true;
	}
	return false;
}

export function isVisibleAscii(value: string): boolean {
	if (value.length === 0) return false;
	for (let index = 0; index < value.length; index += 1) {
		const code = value.charCodeAt(index);
		if (code < 0x21 || code > 0x7e) return false;
	}
	return true;
}
