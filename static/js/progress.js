window.STAGE_LABELS = {
    queued: 'Queued',
    downloading: 'Downloading',
    probing: 'Probing',
    thumbnail: 'Generating thumbnail',
    encoding_mp4: 'Encoding MP4',
    encoding_hls: 'Encoding HLS',
    uploading: 'Uploading to storage',
};

window.stageLabel = function (stage) {
    return window.STAGE_LABELS[stage] || stage;
};

window.formatSpeed = function (bytesPerSec) {
    if (!bytesPerSec) return '';
    const mb = bytesPerSec / (1024 * 1024);
    return mb >= 1 ? mb.toFixed(1) + ' MB/s' : (bytesPerSec / 1024).toFixed(0) + ' KB/s';
};

window.formatRate = function (fps, bytesPerSec) {
    if (fps) return fps.toFixed(1) + ' fps';
    if (bytesPerSec) return window.formatSpeed(bytesPerSec);
    return '';
};
