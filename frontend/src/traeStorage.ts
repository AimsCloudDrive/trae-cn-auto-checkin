// 从 Trae CN 客户端 storage.json 本地解密凭证（Web Crypto 复刻客户端算法）
// 算法：SHA-512 派生密钥 + AES-128-CBC 解密，明文前 64 字节为校验和需跳过

const SALT_A = new Uint8Array([
  82, 9, 106, 213, 48, 54, 165, 56, 191, 64, 163, 158, 129, 243, 215, 251,
  124, 227, 57, 130, 155, 47, 255, 135, 52, 142, 67, 68, 196, 222, 233, 203,
  84, 123, 148, 50, 166, 194, 35, 61, 238, 76, 149, 11, 66, 250, 195, 78,
  8, 46, 161, 102, 40, 217, 36, 178, 118, 91, 162, 73, 109, 139, 209, 37,
]);
const SALT_B = new Uint8Array([
  31, 221, 168, 51, 136, 7, 199, 49, 177, 18, 16, 89, 39, 128, 236, 95,
  96, 81, 127, 169, 25, 181, 74, 13, 45, 229, 122, 159, 147, 201, 156, 239,
  160, 224, 59, 77, 174, 42, 245, 176, 200, 235, 187, 60, 131, 83, 153, 97,
  23, 43, 4, 126, 186, 119, 214, 38, 225, 105, 20, 99, 85, 33, 12, 125,
]);
const SALT_AES = new Uint8Array(SALT_A.length);
for (let i = 0; i < SALT_A.length; i += 1) SALT_AES[i] = SALT_A[i] ^ SALT_B[i];

const STORAGE_KEY = "iCubeAuthInfo://icube.cloudide";
const DEVICE_PREFIX = "iCubeAuthInfo://icube-dc:";
const DEVICE_RE = /^\d{12,20}$/;

function base64ToBytes(value: string): Uint8Array {
  const binary = atob(value.replace(/\s+/g, ""));
  const bytes = new Uint8Array(binary.length);
  for (let i = 0; i < binary.length; i += 1) bytes[i] = binary.charCodeAt(i);
  return bytes;
}

function concatBytes(...parts: Uint8Array[]): Uint8Array {
  const length = parts.reduce((sum, part) => sum + part.length, 0);
  const result = new Uint8Array(length);
  let offset = 0;
  for (const part of parts) {
    result.set(part, offset);
    offset += part.length;
  }
  return result;
}

async function sha512(data: Uint8Array): Promise<Uint8Array> {
  const subtle = globalThis.crypto?.subtle;
  if (!subtle) throw new Error("当前浏览器不支持 Web Crypto，请在安全的 HTTPS 环境或本机访问");
  const digest = await subtle.digest("SHA-512", data as BufferSource);
  return new Uint8Array(digest);
}

async function decryptValue(encoded: string): Promise<string> {
  const buf = base64ToBytes(encoded);
  if (buf.length < 38) throw new Error("凭证格式无效");
  const randomBytes = buf.slice(6, 38);
  const first = await sha512(randomBytes);
  const derived = await sha512(concatBytes(first, SALT_AES));
  const key = await globalThis.crypto.subtle.importKey(
    "raw",
    derived.slice(0, 16) as BufferSource,
    { name: "AES-CBC" },
    false,
    ["decrypt"],
  );
  const decrypted = await globalThis.crypto.subtle.decrypt(
    { name: "AES-CBC", iv: derived.slice(16, 32) as BufferSource },
    key,
    buf.slice(38) as BufferSource,
  );
  // 明文前 64 字节是校验和，跳过
  return new TextDecoder().decode(new Uint8Array(decrypted).slice(64));
}

export type TraeCredentials = {
  token: string;
  userId: string;
  deviceId: string;
  region: string;
};

export async function parseStorageJson(text: string): Promise<TraeCredentials> {
  let storage: Record<string, unknown>;
  try {
    storage = JSON.parse(text);
  } catch {
    throw new Error("不是有效的 storage.json 文件");
  }

  const encrypted = storage[STORAGE_KEY];
  if (typeof encrypted !== "string" || !encrypted) {
    throw new Error("文件中没有找到登录凭证（iCubeAuthInfo://icube.cloudide），请确认已登录 Trae 客户端");
  }

  let auth: Record<string, unknown>;
  try {
    auth = JSON.parse(await decryptValue(encrypted));
  } catch (error) {
    throw new Error(`凭证解密失败：${(error as Error).message}`);
  }

  const token = typeof auth.token === "string" ? auth.token : "";
  const userIdRaw = auth.userId;
  const userId = typeof userIdRaw === "string" || typeof userIdRaw === "number" ? String(userIdRaw) : "";
  const region = typeof auth.userRegion === "string" && auth.userRegion ? auth.userRegion : "cn";

  let deviceId = "";
  for (const key of Object.keys(storage)) {
    if (key.startsWith(DEVICE_PREFIX)) {
      const candidate = key.slice(DEVICE_PREFIX.length).trim();
      if (DEVICE_RE.test(candidate)) {
        deviceId = candidate;
        break;
      }
    }
    if (key === DEVICE_PREFIX && typeof storage[key] === "string" && DEVICE_RE.test(String(storage[key]).trim())) {
      deviceId = String(storage[key]).trim();
      break;
    }
  }

  if (!token) throw new Error("未找到 JWT token，请确认 Trae 客户端已登录该账号");
  return { token, userId, deviceId, region };
}
