// 临时探测：工坊 MOD 的轮播图（截图）到底能不能拿到
const id = process.argv[2] ?? "2396847377";

const htmlRes = await fetch(`https://steamcommunity.com/sharedfiles/filedetails/?id=${id}`, {
  headers: { "User-Agent": "Mozilla/5.0 (Windows NT 10.0; Win64; x64)" },
});
const html = await htmlRes.text();
console.log("页面状态:", htmlRes.status, "长度:", html.length);

const re = /https:\/\/images\.steamusercontent\.com\/ugc\/\d+\/[0-9A-Fa-f]+\//g;
const urls = [...new Set(html.match(re) ?? [])];
console.log("图片 URL 去重后数量:", urls.length);
console.log(urls.slice(0, 6));

const thumbs = html.match(/id="thumbnails"[\s\S]{0,1200}/);
console.log("thumbnails 区块:", thumbs ? thumbs[0].slice(0, 700).replace(/\s+/g, " ") : "没有");

const shotAttr = [...html.matchAll(/data-screenshotid="(\d+)"/g)].map((m) => m[1]);
console.log("data-screenshotid:", shotAttr);
