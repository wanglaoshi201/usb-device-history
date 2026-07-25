$ErrorActionPreference = "Stop"

Add-Type -AssemblyName System.Drawing

function New-RoundedRectanglePath {
    param(
        [System.Drawing.RectangleF]$Rectangle,
        [float]$Radius
    )

    $diameter = $Radius * 2
    $path = New-Object System.Drawing.Drawing2D.GraphicsPath
    $path.AddArc($Rectangle.X, $Rectangle.Y, $diameter, $diameter, 180, 90)
    $path.AddArc($Rectangle.Right - $diameter, $Rectangle.Y, $diameter, $diameter, 270, 90)
    $path.AddArc($Rectangle.Right - $diameter, $Rectangle.Bottom - $diameter, $diameter, $diameter, 0, 90)
    $path.AddArc($Rectangle.X, $Rectangle.Bottom - $diameter, $diameter, $diameter, 90, 90)
    $path.CloseFigure()
    return $path
}

function New-IconBitmap {
    param([int]$Size)

    $bitmap = New-Object System.Drawing.Bitmap($Size, $Size, [System.Drawing.Imaging.PixelFormat]::Format32bppArgb)
    $graphics = [System.Drawing.Graphics]::FromImage($bitmap)
    try {
        $graphics.SmoothingMode = [System.Drawing.Drawing2D.SmoothingMode]::AntiAlias
        $graphics.PixelOffsetMode = [System.Drawing.Drawing2D.PixelOffsetMode]::HighQuality
        $scale = $Size / 256.0
        $graphics.ScaleTransform($scale, $scale)

        $blue = New-Object System.Drawing.SolidBrush([System.Drawing.ColorTranslator]::FromHtml("#1E40AF"))
        $brightBlue = New-Object System.Drawing.SolidBrush([System.Drawing.ColorTranslator]::FromHtml("#3B82F6"))
        $white = New-Object System.Drawing.SolidBrush([System.Drawing.Color]::White)
        try {
            $background = New-RoundedRectanglePath -Rectangle (New-Object System.Drawing.RectangleF(8, 8, 240, 240)) -Radius 50
            try {
                $graphics.FillPath($blue, $background)
            }
            finally {
                $background.Dispose()
            }

            # USB 符号由粗线段和实心端点组成，小尺寸下仍保持清晰。
            $usbPen = New-Object System.Drawing.Pen([System.Drawing.Color]::White, 18)
            try {
                $usbPen.StartCap = [System.Drawing.Drawing2D.LineCap]::Round
                $usbPen.EndCap = [System.Drawing.Drawing2D.LineCap]::Round
                $graphics.DrawLine($usbPen, 128, 47, 128, 142)
                $graphics.DrawLine($usbPen, 128, 88, 179, 116)
                $graphics.DrawLine($usbPen, 128, 91, 84, 136)
            }
            finally {
                $usbPen.Dispose()
            }
            $graphics.FillPolygon($white, [System.Drawing.PointF[]]@(
                (New-Object System.Drawing.PointF(128, 23)),
                (New-Object System.Drawing.PointF(113, 48)),
                (New-Object System.Drawing.PointF(143, 48))
            ))
            $graphics.FillEllipse($white, 69, 121, 30, 30)
            $graphics.FillRectangle($white, 167, 104, 24, 24)

            # 历史时钟采用双层实心圆和粗指针，避免高 DPI 缩放后的细线锯齿。
            $graphics.FillEllipse($white, 108, 112, 116, 116)
            $graphics.FillEllipse($brightBlue, 118, 122, 96, 96)
            $graphics.FillRectangle($white, 160, 136, 12, 39)
            $hand = New-Object System.Drawing.Drawing2D.GraphicsPath
            try {
                $hand.AddPolygon([System.Drawing.PointF[]]@(
                    (New-Object System.Drawing.PointF(163, 164)),
                    (New-Object System.Drawing.PointF(194, 187)),
                    (New-Object System.Drawing.PointF(186, 197)),
                    (New-Object System.Drawing.PointF(155, 174))
                ))
                $graphics.FillPath($white, $hand)
            }
            finally {
                $hand.Dispose()
            }
        }
        finally {
            $blue.Dispose()
            $brightBlue.Dispose()
            $white.Dispose()
        }
    }
    finally {
        $graphics.Dispose()
    }

    return $bitmap
}

function Write-MultiSizeIcon {
    param(
        [int[]]$Sizes,
        [string]$Path
    )

    $images = New-Object System.Collections.Generic.List[byte[]]
    foreach ($size in $Sizes) {
        $bitmap = New-IconBitmap -Size $size
        $stream = New-Object System.IO.MemoryStream
        try {
            $bitmap.Save($stream, [System.Drawing.Imaging.ImageFormat]::Png)
            $images.Add($stream.ToArray())
        }
        finally {
            $stream.Dispose()
            $bitmap.Dispose()
        }
    }

    $file = [System.IO.File]::Open($Path, [System.IO.FileMode]::Create, [System.IO.FileAccess]::Write)
    $writer = New-Object System.IO.BinaryWriter($file)
    try {
        # ICO 头和目录项必须按 little-endian 写入；图像偏移从目录尾依次累加。
        $writer.Write([uint16]0)
        $writer.Write([uint16]1)
        $writer.Write([uint16]$Sizes.Count)
        $offset = 6 + (16 * $Sizes.Count)
        for ($index = 0; $index -lt $Sizes.Count; $index++) {
            $size = $Sizes[$index]
            $writer.Write([byte]$(if ($size -eq 256) { 0 } else { $size }))
            $writer.Write([byte]$(if ($size -eq 256) { 0 } else { $size }))
            $writer.Write([byte]0)
            $writer.Write([byte]0)
            $writer.Write([uint16]1)
            $writer.Write([uint16]32)
            $writer.Write([uint32]$images[$index].Length)
            $writer.Write([uint32]$offset)
            $offset += $images[$index].Length
        }
        foreach ($image in $images) {
            $writer.Write($image)
        }
    }
    finally {
        $writer.Dispose()
        $file.Dispose()
    }
}

$assetsDirectory = Join-Path (Split-Path -Parent $PSScriptRoot) "assets"
$iconPath = Join-Path $assetsDirectory "app.ico"
Write-MultiSizeIcon -Sizes @(16, 20, 24, 32, 48, 64, 128, 256) -Path $iconPath
