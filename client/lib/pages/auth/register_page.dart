import 'dart:async';

import 'package:chat_client/features/auth/auth_controller.dart';
import 'package:chat_client/shared/l10n/l10n_keys.dart';
import 'package:chat_client/shared/routing/app_routes.dart';
import 'package:chat_client/shared/ui/adaptive_controls.dart';
import 'package:chat_client/shared/ui/app_breakpoints.dart';
import 'package:chat_client/shared/ui/app_spacing.dart';
import 'package:flutter/material.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:go_router/go_router.dart';

class RegisterPage extends ConsumerStatefulWidget {
  const RegisterPage({super.key});

  @override
  ConsumerState<RegisterPage> createState() => _RegisterPageState();
}

class _RegisterPageState extends ConsumerState<RegisterPage> {
  final _formKey = GlobalKey<FormState>();
  final _usernameController = TextEditingController();
  final _emailController = TextEditingController();
  final _displayNameController = TextEditingController();
  final _passwordController = TextEditingController();
  final _inviteCodeController = TextEditingController();
  bool _obscurePassword = true;

  @override
  void initState() {
    super.initState();
    unawaited(
      Future<void>.microtask(() {
        if (mounted) {
          unawaited(ref.read(authControllerProvider.notifier).loadAuthConfig());
        }
      }),
    );
  }

  @override
  void dispose() {
    _usernameController.dispose();
    _emailController.dispose();
    _displayNameController.dispose();
    _passwordController.dispose();
    _inviteCodeController.dispose();
    super.dispose();
  }

  Future<void> _submit() async {
    if (!(_formKey.currentState?.validate() ?? false)) {
      return;
    }
    final ok = await ref.read(authControllerProvider.notifier).register(
          username: _usernameController.text,
          email: _emailController.text,
          password: _passwordController.text,
          displayName: _displayNameController.text,
          inviteCode: _inviteCodeController.text,
        );
    if (!mounted || !ok) return;
    context.go(AppRoutes.home);
  }

  @override
  Widget build(BuildContext context) {
    final isLoading = ref.watch(authControllerProvider.select((s) => s.isLoading));
    final isConfigLoading = ref.watch(authControllerProvider.select((s) => s.isConfigLoading));
    final allowPublicSignup = ref.watch(
      authControllerProvider.select((s) => s.authConfig?.allowPublicSignup ?? true),
    );
    final errorMessage = ref.watch(authControllerProvider.select((s) => s.errorMessage));
    final colors = Theme.of(context).colorScheme;
    final textTheme = Theme.of(context).textTheme;

    return Scaffold(
      appBar: AppBar(title: const Text('Đăng ký tài khoản')),
      body: AdaptiveScrollbar(
        builder: (context, scrollController) => Center(
          child: SingleChildScrollView(
            controller: scrollController,
            physics: AppBreakpoints.scrollPhysicsFor(context),
            padding: const EdgeInsets.all(AppSpacing.md),
            child: ConstrainedBox(
              constraints: const BoxConstraints(maxWidth: 440),
              child: Card(
                child: Padding(
                  padding: const EdgeInsets.all(AppSpacing.lg),
                  child: Form(
                    key: _formKey,
                    child: Column(
                      mainAxisSize: MainAxisSize.min,
                      crossAxisAlignment: CrossAxisAlignment.stretch,
                      children: <Widget>[
                        Row(
                          mainAxisAlignment: MainAxisAlignment.center,
                          children: <Widget>[
                            CircleAvatar(
                              radius: 20,
                              backgroundColor: colors.primaryContainer,
                              foregroundColor: colors.onPrimaryContainer,
                              child: const Icon(Icons.forum_rounded, size: 22),
                            ),
                            const SizedBox(width: AppSpacing.md),
                            Flexible(
                              child: Text('Đăng ký tài khoản', style: textTheme.headlineSmall),
                            ),
                          ],
                        ),
                        const SizedBox(height: AppSpacing.md),
                        if (isConfigLoading) ...<Widget>[
                          const LinearProgressIndicator(minHeight: 2),
                          const SizedBox(height: AppSpacing.sm),
                        ],
                        if (!allowPublicSignup) ...<Widget>[
                          _RegisterNoticeBox(
                            message: L10nKeys.resolve(L10nKeys.errorSignupDisabled),
                            backgroundColor: colors.secondaryContainer,
                            foregroundColor: colors.onSecondaryContainer,
                            icon: Icons.vpn_key_outlined,
                          ),
                          const SizedBox(height: AppSpacing.sm),
                        ],
                        if (errorMessage != null) ...<Widget>[
                          _RegisterNoticeBox(
                            message: errorMessage,
                            backgroundColor: colors.errorContainer,
                            foregroundColor: colors.onErrorContainer,
                            icon: Icons.error_outline,
                          ),
                          const SizedBox(height: AppSpacing.sm),
                        ],
                        TextFormField(
                          controller: _usernameController,
                          decoration: const InputDecoration(
                            labelText: 'Tên người dùng (username)',
                            prefixIcon: Icon(Icons.alternate_email),
                            isDense: true,
                          ),
                          textInputAction: TextInputAction.next,
                          validator: (value) {
                            if (value == null || value.trim().length < 3) {
                              return 'Tên người dùng phải có ít nhất 3 ký tự.';
                            }
                            return null;
                          },
                        ),
                        const SizedBox(height: AppSpacing.sm),
                        TextFormField(
                          controller: _emailController,
                          keyboardType: TextInputType.emailAddress,
                          decoration: const InputDecoration(
                            labelText: 'Email',
                            prefixIcon: Icon(Icons.email_outlined),
                            isDense: true,
                          ),
                          textInputAction: TextInputAction.next,
                          validator: (value) {
                            if (value == null || !value.contains('@')) {
                              return 'Email không hợp lệ.';
                            }
                            return null;
                          },
                        ),
                        const SizedBox(height: AppSpacing.sm),
                        TextFormField(
                          controller: _displayNameController,
                          decoration: const InputDecoration(
                            labelText: 'Tên hiển thị',
                            prefixIcon: Icon(Icons.badge_outlined),
                            isDense: true,
                          ),
                          textInputAction: TextInputAction.next,
                          validator: (value) {
                            if (value == null || value.trim().isEmpty) {
                              return 'Vui lòng nhập tên hiển thị.';
                            }
                            return null;
                          },
                        ),
                        const SizedBox(height: AppSpacing.sm),
                        TextFormField(
                          controller: _passwordController,
                          obscureText: _obscurePassword,
                          decoration: InputDecoration(
                            labelText: 'Mật khẩu (tối thiểu 10 ký tự)',
                            prefixIcon: const Icon(Icons.lock_outline),
                            isDense: true,
                            suffixIcon: IconButton(
                              tooltip: _obscurePassword ? 'Hiện mật khẩu' : 'Ẩn mật khẩu',
                              onPressed: () {
                                setState(() {
                                  _obscurePassword = !_obscurePassword;
                                });
                              },
                              icon: Icon(
                                _obscurePassword ? Icons.visibility : Icons.visibility_off,
                              ),
                            ),
                          ),
                          textInputAction: TextInputAction.next,
                          validator: (value) {
                            if (value == null || value.length < 10) {
                              return 'Mật khẩu phải từ 10 ký tự trở lên.';
                            }
                            return null;
                          },
                        ),
                        const SizedBox(height: AppSpacing.sm),
                        TextFormField(
                          controller: _inviteCodeController,
                          decoration: InputDecoration(
                            labelText:
                                allowPublicSignup ? 'Mã mời (tùy chọn)' : 'Mã mời (bắt buộc)',
                            prefixIcon: const Icon(Icons.confirmation_number_outlined),
                            isDense: true,
                          ),
                          textInputAction: TextInputAction.done,
                          onFieldSubmitted: (_) => _submit(),
                          validator: (value) {
                            if (!allowPublicSignup && (value == null || value.trim().isEmpty)) {
                              return 'Máy chủ yêu cầu mã mời hợp lệ để đăng ký.';
                            }
                            return null;
                          },
                        ),
                        const SizedBox(height: AppSpacing.md),
                        FilledButton(
                          onPressed: isLoading ? null : _submit,
                          child: isLoading
                              ? const AdaptiveLoadingIndicator(size: 18)
                              : const Text('Tạo tài khoản'),
                        ),
                      ],
                    ),
                  ),
                ),
              ),
            ),
          ),
        ),
      ),
    );
  }
}

class _RegisterNoticeBox extends StatelessWidget {
  const _RegisterNoticeBox({
    required this.message,
    required this.backgroundColor,
    required this.foregroundColor,
    required this.icon,
  });

  final String message;
  final Color backgroundColor;
  final Color foregroundColor;
  final IconData icon;

  @override
  Widget build(BuildContext context) {
    return DecoratedBox(
      decoration: BoxDecoration(
        color: backgroundColor,
        borderRadius: BorderRadius.circular(AppRadii.sm),
      ),
      child: Padding(
        padding: const EdgeInsets.symmetric(
          horizontal: AppSpacing.md,
          vertical: AppSpacing.sm,
        ),
        child: Row(
          children: <Widget>[
            Icon(icon, size: 18, color: foregroundColor),
            const SizedBox(width: AppSpacing.sm),
            Expanded(
              child: Text(
                message,
                style: Theme.of(context).textTheme.bodySmall?.copyWith(color: foregroundColor),
              ),
            ),
          ],
        ),
      ),
    );
  }
}
